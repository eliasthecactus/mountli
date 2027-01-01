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
        planned = true
        thread(name = "mountli send") {
            val left = try {
                Mountli.device(this).finish()
            } catch (failure: Failure) {
                Log.w(TAG, "nothing can be sent: ${failure.javaClass.simpleName}")
                true
            }
            // With something left, Android starts this job again, a bit later each time.
            planned = left
            // A change from the last moment has relied on this job.
            if (!left && Mountli.device(this).waiting()) plan(this) else jobFinished(params, left)
        }
        return true
    }

    /** The time is over, or the network is gone. Android starts the job again as soon as it can. */
    override fun onStopJob(params: JobParameters): Boolean = true

    companion object {
        private const val TAG = "mountli"
        internal const val ID = 8718

        /** Whether a job will still look at everything. After a start, only Android knows. */
        @Volatile
        private var planned: Boolean? = null

        @Synchronized
        fun plan(context: Context) {
            val jobs = context.getSystemService(JobScheduler::class.java)
            if (planned ?: (jobs.getPendingJob(ID) != null)) return
            planned = true
            jobs.schedule(
                JobInfo.Builder(ID, ComponentName(context, SendJob::class.java))
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setPersisted(true)
                    .build(),
            )
        }
    }
}
