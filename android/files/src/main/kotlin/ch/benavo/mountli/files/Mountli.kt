package ch.benavo.mountli.files

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.provider.DocumentsContract
import uniffi.mountli_ffi.Device
import uniffi.mountli_ffi.Observer

/** The engine. There is one in this process, for the window of the app and for the documents provider. */
internal object Mountli {
    private var device: Device? = null

    /** Waits until the locations are there. The window uses the same folder, see `src-tauri/src/lib.rs`. */
    @Synchronized
    fun device(context: Context): Device =
        device ?: Device.open(context.noBackupFilesDir.path, News(context.applicationContext)).also {
            device = it
            listen(context, it)
        }

    /** Android says at once which network there is, and then every change. Without one, nothing can be sent anyway. */
    private fun listen(context: Context, device: Device) {
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, can: NetworkCapabilities) =
                device.network(!can.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
        }
        context.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(callback)
    }

    fun authority(context: Context): String = "${context.packageName}.files"

    /** Tells Android what has changed, so that an open folder shows it. */
    private class News(private val context: Context) : Observer {
        private val authority = authority(context)

        override fun locations() {
            tell(DocumentsContract.buildRootsUri(authority))
            PhotoJob.plan(context)
        }

        override fun folder(location: String, folder: ULong?) = tell(
            if (folder == null) {
                // Reaches everybody who looks at any folder.
                Uri.parse("content://$authority/document")
            } else {
                DocumentsContract.buildChildDocumentsUri(authority, documentId(location, folder))
            },
        )

        override fun waiting(saving: Boolean) = SendJob.plan(context, saving)

        private fun tell(what: Uri) = context.contentResolver.notifyChange(what, null)
    }
}

/** What Android calls a file: its location and its number there. The number stays when the file gets another name. */
internal fun documentId(location: String, id: ULong): String = "$location/$id"
