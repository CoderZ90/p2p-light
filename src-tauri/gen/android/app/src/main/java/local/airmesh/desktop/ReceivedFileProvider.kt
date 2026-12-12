package local.airmesh.desktop

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID

class ReceivedFileProvider : ContentProvider() {
    companion object {
        fun mime(file: File): String =
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase())
                ?: "application/octet-stream"

        private fun root(context: Context) = File(context.applicationInfo.dataDir, "received").canonicalFile

        fun receivedFile(context: Context, file: File): File {
            val canonical = file.canonicalFile
            val folder = canonical.parentFile ?: throw FileNotFoundException()
            if (folder.parentFile != root(context) || !canonical.isFile) throw FileNotFoundException()
            UUID.fromString(folder.name)
            return canonical
        }

        fun uri(context: Context, file: File): Uri {
            val canonical = receivedFile(context, file)
            return Uri.Builder().scheme("content").authority(context.packageName + ".received")
                .appendPath(canonical.parentFile!!.name).appendPath(canonical.name).build()
        }
    }

    private fun resolve(uri: Uri): File {
        val context = context ?: throw FileNotFoundException()
        val parts = uri.pathSegments
        if (parts.size != 2) throw FileNotFoundException()
        val (folder, name) = parts
        val file = File(File(root(context), folder), name)
        if (Companion.uri(context, file) != uri) throw FileNotFoundException()
        return file
    }

    override fun onCreate() = true

    override fun getType(uri: Uri) = mime(resolve(uri))

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw FileNotFoundException()
        return ParcelFileDescriptor.open(resolve(uri), ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?,
                       selectionArgs: Array<out String>?, sortOrder: String?): MatrixCursor {
        val file = resolve(uri)
        val columns = projection?.toList()?.toTypedArray()
            ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        return MatrixCursor(columns).apply {
            addRow(columns.map { column ->
                when (column) {
                    OpenableColumns.DISPLAY_NAME -> file.name
                    OpenableColumns.SIZE -> file.length()
                    else -> null
                }
            })
        }
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = 0
}
