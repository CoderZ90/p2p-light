package local.airmesh.desktop

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.provider.MediaStore
import android.util.Base64
import android.webkit.MimeTypeMap
import androidx.activity.result.ActivityResult
import androidx.core.content.FileProvider
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

@TauriPlugin
class AirMeshFiles(private val activity: Activity) : app.tauri.plugin.Plugin(activity) {
    private val updater = AndroidUpdater(activity)
    private val shareReceipt = ShareReceipt<Intent>()
    private var qrCapture: File? = null

    @Command
    fun checkUpdate(invoke: Invoke) = updater.check(invoke)

    @Command
    fun prepareUpdate(invoke: Invoke) = updater.prepare(invoke)

    @Command
    fun launchUpdate(invoke: Invoke) = updater.launch(invoke)

    @Command
    fun backgroundReceivingStatus(invoke: Invoke) {
        activity.runOnUiThread {
            if (BackgroundReceiveService.enabled && !BackgroundReceiveService.canNotify(activity)) {
                BackgroundReceiveService.setEnabled(activity, false)
            }
            invoke.resolveObject(mapOf("enabled" to BackgroundReceiveService.enabled))
        }
    }

    @Command
    fun setBackgroundReceiving(invoke: Invoke) {
        val enabled = invoke.getArgs().getBoolean("enabled")
        activity.runOnUiThread {
            if (enabled && Build.VERSION.SDK_INT >= 37 &&
                activity.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED) {
                invoke.reject("Allow local network access in Android settings to receive files.")
                return@runOnUiThread
            }
            if (enabled && Build.VERSION.SDK_INT >= 33 &&
                activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                (activity as WryActivity).requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS)) {
                    applyBackgroundReceiving(invoke, true)
                }
            } else {
                applyBackgroundReceiving(invoke, enabled)
            }
        }
    }

    private fun applyBackgroundReceiving(invoke: Invoke, enabled: Boolean) {
        if (enabled && !BackgroundReceiveService.canNotify(activity)) {
            invoke.reject("Allow Airpeer notifications in Android settings to receive in the background.")
            return
        }
        try {
            BackgroundReceiveService.setEnabled(activity, enabled)
            invoke.resolveObject(mapOf("enabled" to BackgroundReceiveService.enabled))
        } catch (_: RuntimeException) {
            invoke.reject("Could not start background receiving. Open Airpeer and try again.")
        }
    }

    @Command
    fun updateIncomingNotification(invoke: Invoke) {
        val id = invoke.getArgs().optString("offerId").ifEmpty { null }
        activity.runOnUiThread {
            BackgroundReceiveService.setOffer(id)
            invoke.resolve()
        }
    }

    @Command
    fun captureQrPhoto(invoke: Invoke) {
        activity.runOnUiThread {
            if (qrCapture != null) {
                invoke.reject("The QR camera is already open.")
                return@runOnUiThread
            }
            try {
                val folder = File(activity.cacheDir, "qr-camera")
                folder.mkdirs()
                val photo = File.createTempFile("capture-", ".jpg", folder)
                qrCapture = photo
                val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", photo)
                val camera = Intent(MediaStore.ACTION_IMAGE_CAPTURE).apply {
                    putExtra(MediaStore.EXTRA_OUTPUT, uri)
                    clipData = ClipData.newRawUri("QR photo", uri)
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                }
                startActivityForResult(invoke, camera, "qrPhotoCaptured")
            } catch (_: Exception) {
                qrCapture?.delete()
                qrCapture = null
                invoke.reject("Android’s camera could not be opened.")
            }
        }
    }

    @ActivityCallback
    fun qrPhotoCaptured(invoke: Invoke, result: ActivityResult) {
        val photo = qrCapture
        qrCapture = null
        if (result.resultCode != Activity.RESULT_OK) {
            photo?.delete()
            invoke.resolveObject(emptyMap<String, String>())
            return
        }
        if (photo == null || photo.length() == 0L) {
            photo?.delete()
            invoke.reject("The camera didn’t return a photo.")
            return
        }
        thread(name = "airpeer-qr-photo") {
            try {
                invoke.resolveObject(mapOf("jpeg" to encodeQrPhoto(photo)))
            } catch (_: Exception) {
                invoke.reject("Couldn’t read the camera photo.")
            } finally {
                photo.delete()
            }
        }
    }

    private fun encodeQrPhoto(photo: File): String {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(photo.path, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) throw IOException("Invalid camera photo.")
        val options = BitmapFactory.Options().apply {
            inSampleSize = 1
            while (maxOf(bounds.outWidth, bounds.outHeight) / inSampleSize > 2560) inSampleSize *= 2
        }
        val bitmap = BitmapFactory.decodeFile(photo.path, options) ?: throw IOException("Invalid camera photo.")
        try {
            val bytes = ByteArrayOutputStream()
            if (!bitmap.compress(Bitmap.CompressFormat.JPEG, 92, bytes)) throw IOException("Invalid camera photo.")
            return Base64.encodeToString(bytes.toByteArray(), Base64.NO_WRAP)
        } finally {
            bitmap.recycle()
        }
    }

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

        val uris = data.clipData?.let { clip ->
            (0 until clip.itemCount).mapNotNull { clip.getItemAt(it).uri }
        } ?: listOfNotNull(data.data)
        copySelection(invoke, uris)
    }

    @Suppress("DEPRECATION")
    private fun sharedUris(intent: Intent): List<Uri> {
        val streams = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))
            Intent.ACTION_SEND_MULTIPLE -> intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
            else -> return emptyList()
        }
        return streams.ifEmpty {
            intent.clipData?.let { clip -> (0 until clip.itemCount).mapNotNull { clip.getItemAt(it).uri } }.orEmpty()
        }
    }

    @Command
    fun sharedCount(invoke: Invoke) {
        activity.runOnUiThread {
            val count = runCatching { sharedUris(activity.intent).size }.getOrDefault(0)
            invoke.resolveObject(mapOf("count" to count))
        }
    }

    @Command
    fun takeShared(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                val source = activity.intent
                val uris = sharedUris(source)
                if (uris.isEmpty()) throw IOException("Share files from another Android app first.")
                copySelection(invoke, uris, shareReceipt.forShare(source))
            } catch (_: Exception) {
                invoke.reject("Could not read the Android share. Share the files again.")
            }
        }
    }

    @Command
    fun acknowledgeShared(invoke: Invoke) {
        activity.runOnUiThread {
            if (shareReceipt.acknowledge(activity.intent, invoke.getArgs().getString("token"))) {
                activity.intent = Intent(Intent.ACTION_MAIN)
            }
            invoke.resolve()
        }
    }

    private fun copySelection(invoke: Invoke, uris: List<Uri>, shareToken: String? = null) {
        thread(name = "airmesh-picker") {
            try {
                val args = invoke.getArgs()
                val limit = args.getInt("limit")
                if (uris.size > limit) {
                    throw IOException("Choose up to $limit files at a time.")
                }
                val folder = File(args.getString("folder"))
                val resolver = activity.contentResolver
                val names = uris.map { uri ->
                    if (uri.scheme != "content" || uri.authority == activity.packageName + ".fileprovider") {
                        throw IOException("Android did not provide a supported file URI.")
                    }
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
                invoke.resolveObject(mapOf("names" to names, "share_token" to shareToken))
            } catch (error: Exception) {
                invoke.reject(error.message ?: "Could not read the selected files.")
            }
        }
    }

    @Command
    fun openReceived(invoke: Invoke) {
        val file = File(invoke.getArgs().getString("path"))
        activity.runOnUiThread {
            try {
                val uri = ReceivedFileProvider.uri(activity, file)
                activity.startActivity(Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, ReceivedFileProvider.mime(file))
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                })
                invoke.resolve()
            } catch (error: Exception) {
                invoke.reject("No app could open this received file.")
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

    @Command
    fun exportBatch(invoke: Invoke) {
        showPicker(invoke, Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        }, "batchFolderChosen")
    }

    @ActivityCallback
    fun batchFolderChosen(invoke: Invoke, result: ActivityResult) {
        val tree = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || tree == null) {
            invoke.resolveObject(mapOf("saved" to 0, "failed" to 0))
            return
        }
        val files = invoke.getArgs().getJSONArray("files")
        thread(name = "airpeer-batch-export") {
            try {
                val folder = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
                val resolver = activity.contentResolver
                var saved = 0
                for (index in 0 until files.length()) {
                    if (files.isNull(index)) continue
                    var target: Uri? = null
                    try {
                        val file = ReceivedFileProvider.receivedFile(activity, File(files.getString(index)))
                        target = DocumentsContract.createDocument(resolver, folder, ReceivedFileProvider.mime(file), file.name)
                            ?: throw IOException("Could not create the export file.")
                        val output = resolver.openOutputStream(target, "w")
                            ?: throw IOException("Could not open the export file.")
                        output.use { stream -> file.inputStream().use { it.copyTo(stream, 64 * 1024) } }
                        saved++
                    } catch (_: Exception) {
                        target?.let { runCatching { DocumentsContract.deleteDocument(resolver, it) } }
                    }
                }
                invoke.resolveObject(mapOf("saved" to saved, "failed" to files.length() - saved))
            } catch (_: Exception) {
                invoke.reject("Could not save this batch in the selected folder.")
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
