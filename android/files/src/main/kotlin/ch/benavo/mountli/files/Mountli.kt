package ch.benavo.mountli.files

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread
import uniffi.mountli_ffi.Device
import uniffi.mountli_ffi.Failure
import uniffi.mountli_ffi.Observer

/** The engine. There is one in this process, for the window of the app and for the documents provider. */
internal object Mountli {
    private var device: Device? = null

    /** Android 8 calls nobody when a person says that a Wi-Fi costs money, or no longer does. Somebody has to ask. */
    private val SILENT = Build.VERSION.SDK_INT < Build.VERSION_CODES.P
    private val asking = AtomicBoolean()

    /** Asks again and again while changes wait for a network that costs nothing. */
    private fun ask(context: Context) {
        if (!SILENT || asking.getAndSet(true)) return
        thread(name = "mountli network", isDaemon = true) {
            try {
                do Thread.sleep(10_000) while (device(context).saving())
            } catch (failure: Failure) {
                Log.w("mountli", "nobody asks for the network: ${failure.javaClass.simpleName}")
            } finally {
                asking.set(false)
            }
        }
    }

    /** Waits until the locations are there. The window uses the same folder, see `src-tauri/src/lib.rs`. */
    @Synchronized
    fun device(context: Context): Device {
        val networks = context.getSystemService(ConnectivityManager::class.java)
        val now = device ?: Device.open(context.noBackupFilesDir.path, News(context.applicationContext)).also {
            device = it
            listen(networks, it)
        }
        // Every change of a file comes along here.
        if (SILENT && networks.activeNetwork != null) now.network(networks.isActiveNetworkMetered)
        return now
    }

    /** Android says at once which network there is, and then every change. Without one, nothing can be sent anyway. */
    private fun listen(networks: ConnectivityManager, device: Device) {
        networks.registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(network: Network, can: NetworkCapabilities) {
                    val free = can.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                    device.network(!free || networks.isActiveNetworkMetered)
                }
            },
        )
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

        override fun waiting(saving: Boolean) {
            SendJob.plan(context, saving)
            if (saving) ask(context)
        }

        private fun tell(what: Uri) = context.contentResolver.notifyChange(what, null)
    }
}

/** What Android calls a file: its location and its number there. The number stays when the file gets another name. */
internal fun documentId(location: String, id: ULong): String = "$location/$id"
