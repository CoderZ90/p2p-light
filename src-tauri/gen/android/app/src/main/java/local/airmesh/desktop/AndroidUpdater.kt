package local.airmesh.desktop

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import app.tauri.plugin.Invoke
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.OutputStream
import java.net.URL
import java.security.DigestInputStream
import java.security.MessageDigest
import kotlin.concurrent.thread

internal class AndroidUpdater(private val activity: Activity) {
    private val releases = "https://github.com/CoderZ90/p2p-light/releases"
    private val updateDir = File(activity.cacheDir, "updates")
    private val apk = File(updateDir, "airpeer-update.apk")
    private data class Update(val version: String, val url: String, val digest: String)
    @Volatile private var pending: Update? = null

    private fun download(url: String, limit: Int, output: OutputStream) {
        val connection = URL(url).openConnection() as javax.net.ssl.HttpsURLConnection
        try {
            connection.connectTimeout = 5000
            connection.readTimeout = 15000
            connection.useCaches = false
            connection.inputStream.use { input ->
                val buffer = ByteArray(32 * 1024)
                var total = 0
                while (true) {
                    val count = input.read(buffer)
                    if (count < 0) break
                    total += count
                    require(total <= limit) { "Update exceeds the download limit." }
                    output.write(buffer, 0, count)
                }
            }
        } finally { connection.disconnect() }
    }

    @Suppress("DEPRECATION")
    fun check(invoke: Invoke) {
        val prefs = activity.getSharedPreferences("updates", Context.MODE_PRIVATE)
        if (!prefs.getBoolean("checkOnReturn", false)) {
            invoke.resolveObject(emptyMap<String, String>())
            return
        }
        prefs.edit().remove("checkOnReturn").apply()
        thread(name = "airpeer-update-check") {
            try {
                val body = ByteArrayOutputStream()
                download("$releases/latest/download/latest.json", 65536, body)
                val info = JSONObject(body.toString("UTF-8").removePrefix("\uFEFF")).getJSONObject("android")
                val version = info.getString("version")
                require(version.matches(Regex("""\d{1,5}\.\d{1,3}\.\d{1,3}""")))
                val installed = activity.packageManager.getPackageInfo(activity.packageName, 0).versionName!!
                fun components(v: String) = v.split('.').map { it.toInt() }
                val comparison = components(version).zip(components(installed)).firstOrNull { it.first != it.second }
                if (comparison == null || comparison.first < comparison.second) {
                    apk.delete()
                    invoke.resolveObject(emptyMap<String, String>())
                    return@thread
                }
                val url = "$releases/download/v$version/Airpeer-Android-arm64-$version.apk"
                val digest = info.getString("sha256")
                require(info.getString("url") == url && digest.matches(Regex("[0-9a-f]{64}")))
                pending = Update(version, url, digest)
                invoke.resolveObject(mapOf("version" to version))
            } catch (e: Exception) { invoke.reject(e.message ?: "Update check failed.") }
        }
    }

    private fun matches(file: File, update: Update): Boolean {
        if (!file.isFile) return false
        val hash = MessageDigest.getInstance("SHA-256")
        DigestInputStream(file.inputStream(), hash).use { input ->
            val buffer = ByteArray(32 * 1024)
            while (input.read(buffer) != -1) { /* Stream the APK through the digest. */ }
        }
        return hash.digest().joinToString("") { "%02x".format(it) } == update.digest
    }

    @Suppress("DEPRECATION")
    fun prepare(invoke: Invoke) {
        thread(name = "airpeer-update-download") {
            try {
                val update = requireNotNull(pending?.takeIf { it.version == invoke.getArgs().getString("version") })
                if (!matches(apk, update)) {
                    check(updateDir.isDirectory || updateDir.mkdirs()) { "Could not open the update cache." }
                    val part = File.createTempFile("airpeer-update-", ".part", updateDir)
                    try {
                        part.outputStream().use { download(update.url, 64 * 1024 * 1024, it) }
                        require(matches(part, update)) { "Update checksum mismatch." }
                        check(part.renameTo(apk)) { "Could not save the verified download." }
                    } finally { part.delete() }
                }
                val pm = activity.packageManager
                val archive = requireNotNull(pm.getPackageArchiveInfo(apk.path, PackageManager.GET_SIGNATURES))
                val current = pm.getPackageInfo(activity.packageName, PackageManager.GET_SIGNATURES)
                require(archive.packageName == current.packageName && archive.versionName == update.version &&
                    archive.versionCode > current.versionCode && !current.signatures.isNullOrEmpty() &&
                    archive.signatures?.toSet() == current.signatures?.toSet()) { "APK identity or signing certificate mismatch." }
                invoke.resolve()
            } catch (e: Exception) { invoke.reject(e.message ?: "Could not verify the APK.") }
        }
    }

    fun launch(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !activity.packageManager.canRequestPackageInstalls()) {
                    activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + activity.packageName)))
                    invoke.reject("Allow installs from Airpeer, then tap Install update again.")
                    return@runOnUiThread
                }
                val uri = FileProvider.getUriForFile(activity, activity.packageName + ".fileprovider", apk)
                activity.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
                invoke.resolve()
            } catch (e: Exception) { invoke.reject(e.message ?: "Could not open the system installer.") }
        }
    }
}
