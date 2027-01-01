package ch.benavo.mountli.files

import android.database.Cursor
import android.database.MatrixCursor
import android.os.Bundle
import android.os.CancellationSignal
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.util.Log
import android.webkit.MimeTypeMap
import java.io.FileNotFoundException
import java.io.IOException
import kotlin.concurrent.thread
import uniffi.mountli_ffi.Device
import uniffi.mountli_ffi.Failure
import uniffi.mountli_ffi.OpenDocument

/**
 * Shows the locations in Android's own Files app and in every dialogue that opens or saves a file. It translates
 * between the system and Mountli and decides nothing itself.
 *
 * Android calls these functions on threads that may wait for the server.
 */
class FilesProvider : DocumentsProvider() {
    private val device: Device get() = Mountli.device(context!!)
    private val authority by lazy { Mountli.authority(context!!) }
    private val top by lazy { device.top() }

    /** Android creates this with the process, whatever it was started for. What still waits for a server goes on. */
    override fun onCreate(): Boolean {
        thread(name = "mountli start") {
            try {
                device
            } catch (failure: Failure) {
                Log.e(TAG, "Mountli cannot start: ${failure.javaClass.simpleName}")
            }
        }
        return true
    }

    override fun queryRoots(projection: Array<String>?): Cursor {
        val cursor = MatrixCursor(projection ?: ROOT)
        cursor.setNotificationUri(context!!.contentResolver, DocumentsContract.buildRootsUri(authority))
        for (root in answered { device.roots() }) {
            val writable = if (root.readOnly) 0 else Root.FLAG_SUPPORTS_CREATE
            cursor.newRow()
                .add(Root.COLUMN_ROOT_ID, root.location)
                .add(Root.COLUMN_DOCUMENT_ID, documentId(root.location, top))
                .add(Root.COLUMN_TITLE, root.name)
                .add(Root.COLUMN_SUMMARY, root.service)
                .add(Root.COLUMN_FLAGS, FIND or writable)
                .add(Root.COLUMN_MIME_TYPES, "*/*")
                .add(Root.COLUMN_ICON, R.drawable.mountli)
        }
        return cursor
    }

    override fun queryDocument(documentId: String, projection: Array<String>?): Cursor {
        val (location, id) = place(documentId)
        val cursor = MatrixCursor(projection ?: DOCUMENT)
        add(cursor, location, answered { device.about(location, id) })
        return cursor
    }

    override fun queryChildDocuments(parent: String, projection: Array<String>?, sortOrder: String?): Cursor {
        val (location, id) = place(parent)
        val listing = answered { device.list(location, id) }
        val cursor = MatrixCursor(projection ?: DOCUMENT, listing.documents.size)
        cursor.setNotificationUri(context!!.contentResolver, DocumentsContract.buildChildDocumentsUri(authority, parent))
        // The Files app then shows that there is more to come, and asks again when it hears of a change.
        cursor.extras = Bundle().apply { putBoolean(DocumentsContract.EXTRA_LOADING, listing.loading) }
        for (document in listing.documents) add(cursor, location, document)
        return cursor
    }

    /** Only what is known on this device. The server is not asked. */
    override fun querySearchDocuments(root: String, text: String, projection: Array<String>?): Cursor {
        val cursor = MatrixCursor(projection ?: DOCUMENT)
        for (document in answered { device.search(root, text) }) add(cursor, root, document)
        return cursor
    }

    override fun queryRecentDocuments(root: String, projection: Array<String>?): Cursor {
        val cursor = MatrixCursor(projection ?: DOCUMENT)
        for (document in answered { device.recent(root) }) add(cursor, root, document)
        return cursor
    }

    override fun isChildDocument(parent: String, documentId: String): Boolean = try {
        findDocumentPath(parent, documentId)
        true
    } catch (_: FileNotFoundException) {
        false
    }

    override fun findDocumentPath(parent: String?, child: String): DocumentsContract.Path {
        val (location, id) = place(child)
        val way = answered { device.way(location, id) }.map { documentId(location, it) }
        if (parent == null) return DocumentsContract.Path(location, way)
        if (parent !in way) throw FileNotFoundException("This is somewhere else.")
        return DocumentsContract.Path(null, way.dropWhile { it != parent })
    }

    override fun createDocument(parent: String, mimeType: String, name: String): String {
        val (location, id) = place(parent)
        val folder = mimeType == Document.MIME_TYPE_DIR
        // Programs may leave the ending to the system.
        val ending = MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType)
        val whole = if (folder || ending == null || name.lastIndexOf('.') > 0) name else "$name.$ending"
        return documentId(location, answered { device.create(location, id, whole, folder) }.id)
    }

    /** The document stays the same one, so there is no new id. */
    override fun renameDocument(documentId: String, name: String): String? {
        val (location, id) = place(documentId)
        answered { device.rename(location, id, name) }
        return null
    }

    /** Android copies and deletes instead, if this does not work. */
    override fun moveDocument(documentId: String, from: String, to: String): String {
        val (location, id) = place(documentId)
        val (target, parent) = place(to)
        if (target != location) throw UnsupportedOperationException("This is another location.")
        answered { device.relocate(location, id, parent) }
        return documentId
    }

    override fun deleteDocument(documentId: String) {
        val (location, id) = place(documentId)
        answered { device.remove(location, id) }
    }

    /** A file that is read and written piece by piece, wherever the program wants to. */
    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        val (location, id) = place(documentId)
        val how = ParcelFileDescriptor.parseMode(mode)
        val write = how and ParcelFileDescriptor.MODE_WRITE_ONLY != 0
        val empty = how and ParcelFileDescriptor.MODE_TRUNCATE != 0
        val file = answered { device.openFile(location, id, write, empty) }
        // Every open file has a thread, so that a slow one does not stop the others.
        val thread = HandlerThread("mountli file").apply { start() }
        val pieces = Pieces(file, thread)
        try {
            val descriptor = context!!.getSystemService(StorageManager::class.java)
                .openProxyFileDescriptor(how and ParcelFileDescriptor.MODE_READ_WRITE, pieces, Handler(thread.looper))
            // Android knows "append" here, and then writes at the beginning.
            if (how and ParcelFileDescriptor.MODE_APPEND != 0) Os.lseek(descriptor.fileDescriptor, 0, OsConstants.SEEK_END)
            return descriptor
        } catch (problem: IOException) {
            pieces.onRelease()
            throw FileNotFoundException("The file cannot be opened.").apply { initCause(problem) }
        }
    }

    private class Pieces(private val file: OpenDocument, private val thread: HandlerThread) :
        ProxyFileDescriptorCallback() {
        override fun onGetSize(): Long = translated("size") { file.size().toLong() }

        override fun onRead(offset: Long, size: Int, data: ByteArray): Int = translated("read") {
            val bytes = file.read(offset.toULong(), size.toUInt())
            bytes.copyInto(data)
            bytes.size
        }

        override fun onWrite(offset: Long, size: Int, data: ByteArray): Int = translated("write") {
            file.write(offset.toULong(), if (data.size == size) data else data.copyOf(size))
            size
        }

        override fun onFsync() = translated("save") { file.save() }

        override fun onRelease() {
            try {
                onFsync()
            } catch (_: ErrnoException) {
                // The program has closed the file and does not listen any more. The log has the reason.
            }
            file.close()
            thread.quitSafely()
        }

        /** A program only gets a number. */
        private fun <T> translated(what: String, work: () -> T): T = try {
            work()
        } catch (failure: Failure) {
            Log.w(TAG, "$what: ${failure.javaClass.simpleName}")
            throw ErrnoException(
                what,
                when (failure) {
                    is Failure.Absent -> OsConstants.ENOENT
                    is Failure.Full -> OsConstants.ENOSPC
                    is Failure.Denied -> OsConstants.EACCES
                    else -> OsConstants.EIO
                },
            )
        }
    }

    private fun add(cursor: MatrixCursor, location: String, document: uniffi.mountli_ffi.Document) {
        val flags = when {
            document.readOnly -> 0
            document.id == top -> Document.FLAG_DIR_SUPPORTS_CREATE
            document.folder -> Document.FLAG_DIR_SUPPORTS_CREATE or CHANGE
            else -> Document.FLAG_SUPPORTS_WRITE or CHANGE
        }
        cursor.newRow()
            .add(Document.COLUMN_DOCUMENT_ID, documentId(location, document.id))
            .add(Document.COLUMN_DISPLAY_NAME, document.name)
            .add(Document.COLUMN_MIME_TYPE, if (document.folder) Document.MIME_TYPE_DIR else type(document.name))
            .add(Document.COLUMN_SIZE, if (document.folder) null else document.size.toLong())
            .add(Document.COLUMN_LAST_MODIFIED, document.modified.toEpochMilli().takeIf { it > 0 })
            .add(Document.COLUMN_FLAGS, flags)
    }

    private fun type(name: String): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"

    private fun place(documentId: String): Pair<String, ULong> {
        val id = documentId.substringAfter('/', "").toULongOrNull() ?: throw FileNotFoundException("This is no document.")
        return documentId.substringBefore('/') to id
    }

    /** The one kind of exception that reaches other programs. */
    private fun <T> answered(work: () -> T): T = try {
        work()
    } catch (failure: Failure) {
        Log.w(TAG, "something does not work: ${failure.javaClass.simpleName}")
        throw FileNotFoundException(failure.message).apply { initCause(failure) }
    }

    private companion object {
        const val TAG = "mountli"
        const val FIND = Root.FLAG_SUPPORTS_IS_CHILD or Root.FLAG_SUPPORTS_SEARCH or Root.FLAG_SUPPORTS_RECENTS
        const val CHANGE =
            Document.FLAG_SUPPORTS_DELETE or Document.FLAG_SUPPORTS_RENAME or Document.FLAG_SUPPORTS_MOVE

        val ROOT = arrayOf(
            Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_SUMMARY, Root.COLUMN_FLAGS,
            Root.COLUMN_MIME_TYPES, Root.COLUMN_ICON,
        )

        val DOCUMENT = arrayOf(
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE,
            Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS,
        )
    }
}
