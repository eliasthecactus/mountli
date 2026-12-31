package ch.benavo.mountli.files

import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.os.CancellationSignal
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.system.ErrnoException
import android.system.OsConstants
import android.util.Log
import android.webkit.MimeTypeMap
import java.io.FileNotFoundException
import uniffi.mountli_ffi.Item
import uniffi.mountli_ffi.Location
import uniffi.mountli_ffi.OpenFile
import uniffi.mountli_ffi.Problem

/**
 * Shows a location in Android's own Files app and in every "Open file" dialogue. It translates between the system and
 * Mountli and decides nothing itself. Read only for now.
 *
 * Android calls these functions on threads that may wait for the server. For now the path of a file is its identity,
 * which is enough as long as nothing can be renamed.
 */
class FilesProvider : DocumentsProvider() {
    private var known: Pair<String, Location>? = null

    override fun onCreate(): Boolean = true

    override fun queryRoots(projection: Array<String>?): Cursor {
        val cursor = MatrixCursor(projection ?: ROOT)
        if (address(context!!) == null) return cursor
        cursor.newRow()
            .add(Root.COLUMN_ROOT_ID, "proof")
            .add(Root.COLUMN_DOCUMENT_ID, "/")
            .add(Root.COLUMN_TITLE, "Mountli")
            .add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_IS_CHILD)
            .add(Root.COLUMN_MIME_TYPES, "*/*")
            .add(Root.COLUMN_ICON, android.R.drawable.ic_menu_agenda)
        return cursor
    }

    override fun queryDocument(documentId: String, projection: Array<String>?): Cursor {
        val cursor = MatrixCursor(projection ?: DOCUMENT)
        if (documentId == "/") add(cursor, "/", Item("Mountli", true, 0u, null)) else add(cursor, documentId, item(documentId))
        return cursor
    }

    override fun queryChildDocuments(parent: String, projection: Array<String>?, sortOrder: String?): Cursor {
        val items = translated { location().list(parent) }
        val cursor = MatrixCursor(projection ?: DOCUMENT, items.size)
        for (item in items) add(cursor, "${parent.trimEnd('/')}/${item.name}", item)
        return cursor
    }

    override fun isChildDocument(parent: String, documentId: String): Boolean =
        documentId.startsWith("${parent.trimEnd('/')}/")

    /** A file that is fetched piece by piece, wherever the program reads. */
    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        if (mode != "r") throw UnsupportedOperationException("Mountli can only read so far.")
        val size = item(documentId).size
        val file = location().open(documentId, size)
        val storage = context!!.getSystemService(StorageManager::class.java)
        // Every open file has a thread, so that a slow one does not stop the others.
        val thread = HandlerThread("mountli file").apply { start() }
        return storage.openProxyFileDescriptor(
            ParcelFileDescriptor.MODE_READ_ONLY,
            Pieces(file, size.toLong(), thread),
            Handler(thread.looper),
        )
    }

    private class Pieces(private val file: OpenFile, private val size: Long, private val thread: HandlerThread) :
        ProxyFileDescriptorCallback() {
        override fun onGetSize(): Long = size

        override fun onRead(offset: Long, size: Int, data: ByteArray): Int {
            val bytes = try {
                file.read(offset.toULong(), size.toUInt())
            } catch (problem: Problem) {
                Log.w(TAG, "a file cannot be read: ${problem.javaClass.simpleName}")
                throw ErrnoException("read", OsConstants.EIO)
            }
            bytes.copyInto(data)
            return bytes.size
        }

        override fun onRelease() {
            file.close()
            thread.quitSafely()
        }
    }

    @Synchronized
    private fun location(): Location {
        val address = address(context!!) ?: throw FileNotFoundException("There is no location.")
        known?.let { (from, location) -> if (from == address) return location }
        return Location.webdav(address, "", "").also { known = address to it }
    }

    private fun item(path: String): Item {
        val parent = path.substringBeforeLast('/').ifEmpty { "/" }
        val name = path.substringAfterLast('/')
        return translated { location().list(parent) }.firstOrNull { it.name == name }
            ?: throw FileNotFoundException("There is no such file or folder.")
    }

    private fun add(cursor: MatrixCursor, path: String, item: Item) {
        cursor.newRow()
            .add(Document.COLUMN_DOCUMENT_ID, path)
            .add(Document.COLUMN_DISPLAY_NAME, item.name)
            .add(Document.COLUMN_MIME_TYPE, if (item.folder) Document.MIME_TYPE_DIR else type(item.name))
            .add(Document.COLUMN_SIZE, if (item.folder) null else item.size.toLong())
            .add(Document.COLUMN_LAST_MODIFIED, item.modified?.toEpochMilli())
            .add(Document.COLUMN_FLAGS, 0)
    }

    private fun type(name: String): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"

    /** Android shows the text of this exception and stays usable. */
    private fun <T> translated(work: () -> T): T = try {
        work()
    } catch (problem: Problem) {
        Log.w(TAG, "a folder cannot be listed: ${problem.javaClass.simpleName}")
        throw FileNotFoundException(problem.message).apply { initCause(problem) }
    }

    companion object {
        private const val TAG = "mountli"

        private val ROOT = arrayOf(
            Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_FLAGS, Root.COLUMN_MIME_TYPES,
            Root.COLUMN_ICON,
        )

        private val DOCUMENT = arrayOf(
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE,
            Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS,
        )

        private fun file(context: Context) = context.filesDir.resolve("proof-address")

        private fun address(context: Context): String? = file(context).takeIf { it.exists() }?.readText()

        /** Shows the files of this server from now on. `null` takes them away. */
        fun show(context: Context, address: String?) {
            if (address == null) file(context).delete() else file(context).writeText(address)
        }
    }
}
