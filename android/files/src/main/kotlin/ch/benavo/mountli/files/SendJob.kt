package ch.benavo.mountli.files

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.util.Log
import kotlin.concurrent.thread
import uniffi.mountli_ffi.Failure

/**
 * Keeps the app alive until the servers have every change. Without it, Android stops the app soon after the last
 * program has closed its file. The changes are safe on this device by then, but would only leave with the next start.
 */
class SendJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        // It looks at everything, whatever network it has waited for.
        planned = JobInfo.NETWORK_TYPE_ANY
        thread(name = "mountli send") {
            val device = try {
                Mountli.device(this)
            } catch (failure: Failure) {
                Log.w(TAG, "nothing can be sent: ${failure.javaClass.simpleName}")
                return@thread jobFinished(params, true)
            }
            val left = device.finish()
            when {
                // Another job comes as soon as there is Wi-Fi.
                left && device.saving() -> schedule(this, JobInfo.NETWORK_TYPE_UNMETERED)
                // Android starts this job again, a bit later each time.
                left -> jobFinished(params, true)
                else -> {
                    planned = null
                    // A change from the last moment has relied on this job.
                    if (device.waiting()) schedule(this, wanted(device.saving())) else jobFinished(params, false)
                }
            }
        }
        return true
    }

    /** The time is over, or the network is gone. Android starts the job again as soon as it can. */
    override fun onStopJob(params: JobParameters): Boolean = true

    companion object {
        private const val TAG = "mountli"
        internal const val ID = 8718

        /** The network that the next job waits for, if there will be one. After a start, only Android knows. */
        @Volatile
        private var planned: Int? = null

        private fun wanted(saving: Boolean) = if (saving) JobInfo.NETWORK_TYPE_UNMETERED else JobInfo.NETWORK_TYPE_ANY

        /** With `saving`, everything that is left waits for a network that costs nothing. */
        @Synchronized
        fun plan(context: Context, saving: Boolean) {
            val jobs = context.getSystemService(JobScheduler::class.java)
            @Suppress("DEPRECATION")
            val next = planned ?: jobs.getPendingJob(ID)?.networkType
            // One that starts with any network also looks at what waits for Wi-Fi.
            if (next != JobInfo.NETWORK_TYPE_ANY && next != wanted(saving)) schedule(context, wanted(saving))
        }

        /** Takes the place of the one before, also if that one is still running. */
        @Synchronized
        private fun schedule(context: Context, network: Int) {
            planned = network
            context.getSystemService(JobScheduler::class.java).schedule(
                JobInfo.Builder(ID, ComponentName(context, SendJob::class.java))
                    .setRequiredNetworkType(network)
                    .setPersisted(true)
                    .build(),
            )
        }
    }
}
