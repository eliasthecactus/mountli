package ch.benavo.mountli.files

import android.app.ActivityManager
import android.content.ContentProviderClient
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.system.ErrnoException
import android.system.Os
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Proves that a location really is a place for files on Android. The conditions are in docs/develop/systems.md, the
 * server is `mountli-testserver` on the computer that runs the emulator.
 */
@RunWith(AndroidJUnit4::class)
class ProofTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val authority = "${context.packageName}.files"

    @Before
    fun show() {
        control("back")
        FilesProvider.show(context, SERVER)
    }

    @After
    fun comeBack() {
        control("back")
    }

    @Test
    fun aFolderWithAThousandFilesAppearsAtOnce() {
        val start = SystemClock.elapsedRealtime()
        val names = names("/Many files")
        val took = SystemClock.elapsedRealtime() - start
        Log.i(TAG, "listing ${names.size} files took $took ms")
        assertEquals(1000, names.size)
        assertTrue("$took ms", took < 3_000)
        assertTrue(names("/").contains("Grüsse & more #1 100% 📎.txt"))
    }

    @Test
    fun aGigabyteIsCopiedWithoutAMistake() {
        val start = SystemClock.elapsedRealtime()
        val sum = MessageDigest.getInstance("SHA-256")
        var total = 0L
        ParcelFileDescriptor.AutoCloseInputStream(open(BIG)).use { file ->
            val piece = ByteArray(1 shl 20)
            while (true) {
                val count = file.read(piece)
                if (count < 0) break
                sum.update(piece, 0, count)
                total += count
            }
        }
        Log.i(TAG, "reading 1 GB took ${SystemClock.elapsedRealtime() - start} ms")
        assertEquals(SIZE, total)
        assertEquals(get("/control/sha256?path=${Uri.encode(BIG)}"), sum.digest().joinToString("") { "%02x".format(it) })
    }

    @Test
    fun theMiddleOfAFileDoesNotNeedItsBeginning() {
        val before = asked().size
        val middle = SIZE / 2 + 12_345
        open(BIG).use { file ->
            val piece = ByteArray(1_000)
            assertEquals(1_000, Os.pread(file.fileDescriptor, piece, 0, piece.size, middle))
        }
        val asked = asked().drop(before)
        Log.i(TAG, "reading 1 kB in the middle asked for $asked")
        assertTrue("$asked", asked.isNotEmpty() && asked.all { it.first > middle - (1 shl 20) })
    }

    @Test
    fun aServerThatDisappearsIsAnErrorAndNotAFreeze() {
        open(BIG).use { file ->
            val piece = ByteArray(1 shl 20)
            repeat(20) { Os.read(file.fileDescriptor, piece, 0, piece.size) }
            control("silent")
            val start = SystemClock.elapsedRealtime()
            val answer = within(60) { runCatching { readToEnd(file, piece) } }
            Log.i(TAG, "the program got its error after ${SystemClock.elapsedRealtime() - start} ms: $answer")
            assertTrue("$answer", answer.exceptionOrNull() is ErrnoException)
        }
        control("back")
        SystemClock.sleep(4_000)
        assertEquals(1000, within(20) { names("/Many files") }.size)
    }

    @Test
    fun aCrashInTheMiddleOfATransferLeavesAUsableSystem() {
        open(BIG).use { file ->
            val piece = ByteArray(1 shl 20)
            repeat(20) { Os.read(file.fileDescriptor, piece, 0, piece.size) }
            val manager = context.getSystemService(ActivityManager::class.java)
            val provider = manager.runningAppProcesses.single { it.processName.endsWith(":files") }
            Process.killProcess(provider.pid)
            val answer = within(60) { runCatching { readToEnd(file, piece) } }
            Log.i(TAG, "the reading program got: $answer")
            assertTrue("$answer", answer.isFailure)
        }
        assertEquals(1000, within(20) { names("/Many files") }.size)
    }

    /** "Unstable", because Android otherwise ends this test together with the provider. */
    private fun <T> provider(work: (ContentProviderClient) -> T): T =
        checkNotNull(context.contentResolver.acquireUnstableContentProviderClient(authority)).use(work)

    private fun names(folder: String): List<String> = provider { provider ->
        val children = DocumentsContract.buildChildDocumentsUri(authority, folder)
        checkNotNull(provider.query(children, arrayOf(Document.COLUMN_DISPLAY_NAME), null, null, null)).use {
            buildList { while (it.moveToNext()) add(it.getString(0)) }
        }
    }

    private fun open(path: String): ParcelFileDescriptor = provider { provider ->
        checkNotNull(provider.openFile(DocumentsContract.buildDocumentUri(authority, path), "r"))
    }

    private fun readToEnd(file: ParcelFileDescriptor, piece: ByteArray) {
        do { val count = Os.read(file.fileDescriptor, piece, 0, piece.size) } while (count > 0)
    }

    /** Does the work on another thread, so that a hanging system fails the test instead of stopping it. */
    private fun <T> within(seconds: Long, work: () -> T): T =
        Executors.newSingleThreadExecutor().submit(work).get(seconds, TimeUnit.SECONDS)

    private fun asked(): List<LongRange> =
        get("/control/asked?path=${Uri.encode(BIG)}").lines().filter { it.isNotEmpty() }.map { line ->
            line.split('-').let { (start, end) -> start.toLong()..<end.toLong() }
        }

    private fun control(what: String) {
        val connection = URL("$SERVER/control/$what").openConnection() as HttpURLConnection
        connection.requestMethod = "POST"
        assertEquals(200, connection.responseCode)
    }

    private fun get(path: String): String = URL(SERVER + path).readText()

    private companion object {
        const val TAG = "mountli-proof"

        /** The computer that runs the emulator. */
        const val SERVER = "http://10.0.2.2:8718"
        const val BIG = "/Big film.mov"
        const val SIZE = 1L shl 30
    }
}
