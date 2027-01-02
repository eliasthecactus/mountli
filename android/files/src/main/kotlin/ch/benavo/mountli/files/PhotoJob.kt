package ch.benavo.mountli.files

import android.Manifest.permission
import android.app.job.JobInfo
import android.app.job.JobInfo.TriggerContentUri
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.MediaStore
import android.provider.MediaStore.Files.FileColumns
import android.util.Log
import java.io.File
import java.io.IOException
import java.text.SimpleDateFormat
import java.time.Instant
import java.util.Date
import java.util.Locale
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import uniffi.mountli_ffi.Device
import uniffi.mountli_ffi.Failure
import uniffi.mountli_ffi.Photo

/**
 * Brings the photos and videos of the camera into every location that wants them.
 *
 * There are three jobs. One waits for a new photo, but Android forgets it when the device restarts. One comes every
 * hour, also after a restart. Both of them only make sure that the third one exists, which waits for a network and
 * does the work.
 */
class PhotoJob : JobService() {
    /** Only this one goes on with the next photos. */
    @Volatile
    private var current: JobParameters? = null

    override fun onStartJob(params: JobParameters): Boolean {
        if (params.jobId == BRING) current = params
        thread(name = "mountli photos") {
            val device = try {
                Mountli.device(this)
            } catch (failure: Failure) {
                Log.w(TAG, "no photos can be sent: ${failure.javaClass.simpleName}")
                return@thread jobFinished(params, true)
            }
            val again = params.jobId == BRING && synchronized(WORK) { bring(device, params) }
            if (!again) plan(this, device, after = params.jobId)
            jobFinished(params, again)
        }
        return true
    }

    /** The time is over, or the network is gone. What is on its way can still arrive. */
    override fun onStopJob(params: JobParameters): Boolean {
        if (params.jobId == BRING) current = null
        return true
    }

    /** Says whether it is worth trying again soon. Otherwise the next hour is early enough. */
    private fun bring(device: Device, params: JobParameters): Boolean {
        var again = false
        for (place in device.photoPlaces().filterNot { it.saving }) {
            try {
                val seen = mutableSetOf<Photo>()
                var refused = 0
                do {
                    // While the first ones are on their way, somebody takes the next one.
                    val new = device.newPhotos(place.location, photos(this)).filter(seen::add)
                    for (photos in portions(new)) {
                        if (current !== params) return true
                        val copies = photos.filter { copy(it, File(device.photoCopy(place.location, it))) }
                        try {
                            device.addPhotos(place.location, copies)
                            refused = 0
                        } catch (failure: Failure) {
                            // A server that does not take one video may take all the others.
                            if (failure !is Failure.Denied && failure !is Failure.Exists || ++refused == REFUSED) throw failure
                            Log.w(TAG, "the server does not take some photos")
                        }
                    }
                } while (new.isNotEmpty())
            } catch (failure: Failure) {
                Log.w(TAG, "photos: ${failure.javaClass.simpleName}")
                again = again || failure is Failure.Unreachable
            }
        }
        return again
    }

    /** Says whether the whole photo is there. Somebody may just be deleting or changing it. */
    private fun copy(photo: Photo, to: File): Boolean = try {
        checkNotNull(original(this, photo.number)).use { from -> to.outputStream().use(from::copyTo) }
        to.length().toULong() == photo.size
    } catch (error: Exception) {
        if (error !is IOException && error !is SecurityException && error !is IllegalStateException) throw error
        Log.w(TAG, "a photo cannot be read: ${error.javaClass.simpleName}")
        false
    }

    companion object {
        private const val TAG = "mountli"
        internal const val BRING = 8719
        internal const val NEW = 8720
        internal const val HOUR = 8721

        /** At most this many are copied before the server has them. */
        private const val SOME = 8
        private const val LARGE = 200_000_000uL

        /** After so many portions in a row that nobody wants, it is not about single photos. */
        private const val REFUSED = 5
        private val WORK = Any()

        /** What Android asks a person for. The last one is part of the same question. */
        fun permissions(): Array<String> = when {
            Build.VERSION.SDK_INT >= 33 ->
                arrayOf(permission.READ_MEDIA_IMAGES, permission.READ_MEDIA_VIDEO, permission.ACCESS_MEDIA_LOCATION)
            Build.VERSION.SDK_INT >= 29 ->
                arrayOf(permission.READ_EXTERNAL_STORAGE, permission.ACCESS_MEDIA_LOCATION)
            else -> arrayOf(permission.READ_EXTERNAL_STORAGE)
        }

        fun allowed(context: Context): Boolean =
            context.checkSelfPermission(permissions().first()) == PackageManager.PERMISSION_GRANTED

        /** After somebody has allowed it, or has changed something about the locations. */
        fun plan(context: Context) {
            thread(name = "mountli photos") {
                try {
                    plan(context, Mountli.device(context))
                } catch (failure: Failure) {
                    Log.w(TAG, "photos: ${failure.javaClass.simpleName}")
                }
            }
        }

        /**
         * Starts the jobs that are missing, or ends all of them if nobody wants them. `after` is the one that is about
         * to end. Android still knows it, and hands over to the next one what happens in this moment.
         */
        @Synchronized
        private fun plan(context: Context, device: Device, after: Int? = null) {
            val jobs = context.getSystemService(JobScheduler::class.java)
            val places = device.photoPlaces()
            if (places.isEmpty() || !allowed(context)) {
                return listOf(BRING, NEW, HOUR).forEach(jobs::cancel)
            }
            fun job(id: Int) = JobInfo.Builder(id, ComponentName(context, PhotoJob::class.java))
            if (jobs.getPendingJob(HOUR) == null) {
                jobs.schedule(job(HOUR).setPeriodic(TimeUnit.HOURS.toMillis(1)).setPersisted(true).build())
            }
            if (after == NEW || jobs.getPendingJob(NEW) == null) {
                val all = listOf(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, MediaStore.Video.Media.EXTERNAL_CONTENT_URI)
                val new = job(NEW)
                all.forEach { new.addTriggerContentUri(TriggerContentUri(it, TriggerContentUri.FLAG_NOTIFY_FOR_DESCENDANTS)) }
                jobs.schedule(new.build())
            }
            // After the one that brings them, only what waits for Wi-Fi is left.
            val left = if (after == BRING) places.filter { it.saving } else places
            if (left.isEmpty()) return
            val network = if (left.all { it.saving }) JobInfo.NETWORK_TYPE_UNMETERED else JobInfo.NETWORK_TYPE_ANY
            @Suppress("DEPRECATION")
            val known = jobs.getPendingJob(BRING)?.networkType.takeIf { after != BRING }
            if (known == null || known != network && network == JobInfo.NETWORK_TYPE_ANY) {
                jobs.schedule(job(BRING).setRequiredNetworkType(network).setPersisted(true).build())
            }
        }

        /** A few at once, because each of them needs a moment of its own on the server. */
        private fun portions(photos: List<Photo>): Sequence<List<Photo>> = sequence {
            val next = mutableListOf<Photo>()
            for (photo in photos) {
                if (next.size == SOME || next.isNotEmpty() && next.sumOf { it.size } + photo.size > LARGE) {
                    yield(next.toList())
                    next.clear()
                }
                next += photo
            }
            if (next.isNotEmpty()) yield(next)
        }

        /** Everything that the camera has made, the newest first. */
        private fun photos(context: Context): List<Photo> {
            val types = "${FileColumns.MEDIA_TYPE_IMAGE}, ${FileColumns.MEDIA_TYPE_VIDEO}"
            @Suppress("DEPRECATION")
            val where = "${FileColumns.MEDIA_TYPE} IN ($types) AND ${FileColumns.DATA} LIKE '%/DCIM/%'"
            val columns = arrayOf(FileColumns._ID, FileColumns.DISPLAY_NAME, FileColumns.SIZE, FileColumns.DATE_MODIFIED, TAKEN)
            val month = SimpleDateFormat("yyyy/MM", Locale.ROOT)
            val query = context.contentResolver.query(ALL, columns, where, null, "${FileColumns.DATE_ADDED} DESC")
            return buildList {
                query?.use {
                    while (it.moveToNext()) {
                        val (name, size) = it.getString(1) to it.getLong(2)
                        val taken = it.getLong(4).takeIf { time -> time > 0 } ?: (it.getLong(3) * 1_000)
                        if (name == null || size <= 0) continue
                        add(Photo(it.getLong(0), name, size.toULong(), Instant.ofEpochMilli(taken), month.format(Date(taken))))
                    }
                }
            }
        }

        /** Without a further question, Android removes the place from a photo, and makes another format of some videos. */
        private fun original(context: Context, number: Long) = ContentUris.withAppendedId(ALL, number).let { photo ->
            val exact = Build.VERSION.SDK_INT >= 29 &&
                context.checkSelfPermission(permission.ACCESS_MEDIA_LOCATION) == PackageManager.PERMISSION_GRANTED
            val uri = if (exact) MediaStore.setRequireOriginal(photo) else photo
            if (Build.VERSION.SDK_INT >= 31) {
                val asItIs = Bundle().apply { putBoolean(MediaStore.EXTRA_ACCEPT_ORIGINAL_MEDIA_FORMAT, true) }
                context.contentResolver.openTypedAssetFileDescriptor(uri, "*/*", asItIs)?.createInputStream()
            } else {
                context.contentResolver.openInputStream(uri)
            }
        }

        private val ALL: Uri = MediaStore.Files.getContentUri("external")
        private const val TAKEN = "datetaken"
    }
}
