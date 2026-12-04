package local.airmesh.desktop

import android.app.Activity
import android.content.Intent
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

@TauriPlugin
class AirMeshFiles(private val activity: Activity) : app.tauri.plugin.Plugin(activity) {
    private val updater = AndroidUpdater(activity)

    @Command
    fun checkUpdate(invoke: Invoke) = updater.check(invoke)

    @Command
    fun prepareUpdate(invoke: Invoke) = updater.prepare(invoke)

    @Command
    fun launchUpdate(invoke: Invoke) = updater.launch(invoke)

    @Command
    fun choose(invoke: Invoke) {
        val picker = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            type = "*/*"
            addCategory(Intent.CATEGORY_OPENABLE)
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        showPicker(invoke, picker, "chosen")
    }

    @ActivityCallback
    fun chosen(invoke: Invoke, result: ActivityResult) {
        val data = result.data
        if (result.resultCode != Activity.RESULT_OK || data == null) {
            invoke.resolveObject(mapOf("names" to emptyList<String>()))
            return
        }

        thread(name = "airmesh-picker") {
            try {
                val args = invoke.getArgs()
                val limit = args.getInt("limit")
                val clip = data.clipData
                if (clip != null && clip.itemCount > limit) {
                    throw IOException("Choose up to $limit files at a time.")
                }
                val uris = if (clip != null) {
                    (0 until clip.itemCount).mapNotNull { clip.getItemAt(it).uri }
                } else {
                    listOfNotNull(data.data)
                }
                val folder = File(args.getString("folder"))
                val resolver = activity.contentResolver
                val names = uris.map { uri ->
                    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                        ?.use { cursor -> if (cursor.moveToFirst()) cursor.getString(0) else null }
                        ?: throw IOException("Android could not read a selected filename.")
                    if (name.isBlank() || name == "." || name == ".." || name.contains('/') || name.contains('\\')) {
                        throw IOException("Choose files with supported names.")
                    }
                    val target = File(folder, name)
                    if (!target.createNewFile()) throw IOException("Choose files with distinct names.")
                    val input = resolver.openInputStream(uri) ?: throw IOException("Could not read $name.")
                    input.use { source ->
                        target.outputStream().use { output ->
                            val buffer = ByteArray(64 * 1024)
                            var bytes = 0L
                            while (true) {
                                val count = source.read(buffer)
                                if (count == -1) break
                                bytes += count
                                if (bytes > (1L shl 40)) throw IOException("$name is larger than 1 TiB.")
                                output.write(buffer, 0, count)
                            }
                        }
                    }
                    name
                }
                invoke.resolveObject(mapOf("names" to names))
            } catch (error: Exception) {
                invoke.reject(error.message ?: "Could not read the selected files.")
            }
        }
    }

    @Command
    fun export(invoke: Invoke) {
        val source = File(invoke.getArgs().getString("path"))
        val picker = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(source.extension.lowercase())
                ?: "application/octet-stream"
            addCategory(Intent.CATEGORY_OPENABLE)
            putExtra(Intent.EXTRA_TITLE, source.name)
        }
        showPicker(invoke, picker, "exported")
    }

    @ActivityCallback
    fun exported(invoke: Invoke, result: ActivityResult) {
        val destination = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || destination == null) {
            invoke.resolve()
            return
        }
        thread(name = "airmesh-export") {
            try {
                val source = File(invoke.getArgs().getString("path"))
                val output = activity.contentResolver.openOutputStream(destination, "w")
                    ?: throw IOException("Could not open the selected destination.")
                output.use { file -> source.inputStream().use { it.copyTo(file, 64 * 1024) } }
                invoke.resolve()
            } catch (error: Exception) {
                runCatching { DocumentsContract.deleteDocument(activity.contentResolver, destination) }
                invoke.reject(error.message ?: "Could not save the file.")
            }
        }
    }

    private fun showPicker(invoke: Invoke, picker: Intent, callback: String) {
        activity.runOnUiThread {
            try {
                startActivityForResult(invoke, picker, callback)
            } catch (_: Exception) {
                invoke.reject("Android’s Files picker could not be opened.")
            }
        }
    }
}
