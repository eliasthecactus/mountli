package ch.benavo.mountli.files

import android.app.ActivityManager
import android.content.ContentProviderClient
import android.database.ContentObserver
import android.media.MediaScannerConnection
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.system.ErrnoException
import android.system.Os
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.io.FileNotFoundException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.random.Random
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeFalse
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Proves that a location really is a place for files on Android. The conditions are in docs/develop/systems.md, the
 * server is `mountli-testserver` on the computer that runs the emulator.
 */
@RunWith(AndroidJUnit4::class)
class ProofTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val resolver = context.contentResolver
    private val authority = "${context.packageName}.files"

    /** The folder that holds everything in the location. */
    private lateinit var top: String

    @Before
    fun start() {
        control("back")
        top = newLocation()
    }

    @After
    fun comeBack() {
        control("back")
    }

    @Test
    fun aFolderWithAThousandFilesAppearsAtOnce() {
        val folder = find(top, "Many files")
        val start = SystemClock.elapsedRealtime()
        val files = list(folder)
        val took = SystemClock.elapsedRealtime() - start
        Log.i(TAG, "listing ${files.size} files took $took ms")
        assertEquals(1000, files.size)
        assertTrue("$took ms", took < 3_000)
        assertTrue(list(top).containsKey("Grüsse & more #1 100% 📎.txt"))
    }

    @Test
    fun aGigabyteIsCopiedWithoutAMistake() {
        val big = find(top, BIG)
        val start = SystemClock.elapsedRealtime()
        val sum = MessageDigest.getInstance("SHA-256")
        var total = 0L
        ParcelFileDescriptor.AutoCloseInputStream(open(big)).use { file ->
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
        assertEquals(checksum("/$BIG"), text(sum))
    }

    @Test
    fun theMiddleOfAFileDoesNotNeedItsBeginning() {
        val big = find(top, BIG)
        val before = asked().size
        val middle = SIZE / 2 + 12_345
        open(big).use { file ->
            val piece = ByteArray(1_000)
            assertEquals(1_000, Os.pread(file.fileDescriptor, piece, 0, piece.size, middle))
        }
        val asked = asked().drop(before)
        Log.i(TAG, "reading 1 kB in the middle asked for $asked")
        assertTrue("$asked", asked.isNotEmpty() && asked.all { it.first > middle - (1 shl 20) })
    }

    @Test
    fun aServerThatDisappearsIsAnErrorAndNotAFreeze() {
        open(find(top, BIG)).use { file ->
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
        assertEquals(1000, within(20) { list(find(top, "Many files")) }.size)
    }

    /** Android's Files app reports a provider that takes more than 20 seconds, and the system ends it. */
    @Test
    fun aFolderThatTakesLongIsStillLoading() {
        val children = DocumentsContract.buildChildDocumentsUri(authority, find(top, "Many files"))
        control("silent")
        val loading = within(20) {
            provider { provider ->
                checkNotNull(provider.query(children, null, null, null, null)).use {
                    assertEquals(0, it.count)
                    it.extras.getBoolean(DocumentsContract.EXTRA_LOADING)
                }
            }
        }
        assertTrue(loading)
        control("back")
        eventually(30) { list(find(top, "Many files")).size == 1000 }
    }

    @Test
    fun aCrashInTheMiddleOfATransferLeavesAUsableSystem() {
        open(find(top, BIG)).use { file ->
            val piece = ByteArray(1 shl 20)
            repeat(20) { Os.read(file.fileDescriptor, piece, 0, piece.size) }
            crash()
            val answer = within(60) { runCatching { readToEnd(file, piece) } }
            Log.i(TAG, "the reading program got: $answer")
            assertTrue("$answer", answer.isFailure)
        }
        // For a moment, Android may still hand out the process that is gone.
        eventually(20) { runCatching { list(find(top, "Many files")).size }.getOrNull() == 1000 }
    }

    @Test
    fun whatAProgramWritesArrivesOnTheServer() {
        val folder = create(top, Document.MIME_TYPE_DIR, "Written here")
        val film = create(folder, "video/mp4", "Film.mp4")
        val sum = MessageDigest.getInstance("SHA-256")
        val start = SystemClock.elapsedRealtime()
        ParcelFileDescriptor.AutoCloseOutputStream(open(film, "w")).use { file ->
            repeat(100) { number ->
                val piece = Random(number).nextBytes(1 shl 20)
                sum.update(piece)
                file.write(piece)
            }
        }
        val written = SystemClock.elapsedRealtime()
        val wanted = text(sum)
        eventually(120) { checksum("/Written here/Film.mp4") == wanted }
        Log.i(TAG, "writing 100 MB took ${written - start} ms, the server had it ${SystemClock.elapsedRealtime() - written} ms later")

        // The name is taken, and the ending is missing.
        create(folder, "video/mp4", "Film.mp4")
        create(folder, "text/plain", "Letter")
        assertEquals(setOf("Film.mp4", "Film (1).mp4", "Letter.txt"), list(folder).keys)
        eventually(30) { server("/Written here/Letter.txt")?.size == 0 && server("/Written here/Film (1).mp4")?.size == 0 }
    }

    @Test
    fun aProgramChangesAPartOfAFile() {
        val path = "/Notes/Deep.txt"
        val id = find(find(top, "Notes"), "Deep.txt")
        val content = checkNotNull(server(path))
        open(id, "rw").use { file ->
            assertEquals(4, Os.pwrite(file.fileDescriptor, "here".toByteArray(), 0, 4, 50_000))
            Os.fsync(file.fileDescriptor)
        }
        "here".toByteArray().copyInto(content, 50_000)
        assertArrayEquals(content, read(id))
        eventually(30) { server(path).contentEquals(content) }

        write(id, "wa", "the end")
        eventually(30) { server(path).contentEquals(content + "the end".toByteArray()) }
        write(id, "wt", "all new")
        eventually(30) { server(path).contentEquals("all new".toByteArray()) }
    }

    @Test
    fun aFileStaysTheSameWithAnotherNameAndInAnotherFolder() {
        val from = create(top, Document.MIME_TYPE_DIR, "From")
        val to = create(top, Document.MIME_TYPE_DIR, "To")
        val letter = create(from, "text/plain", "Letter.txt")
        write(letter, "wt", "hello")
        eventually(30) { server("/From/Letter.txt").contentEquals("hello".toByteArray()) }

        assertEquals(uri(letter), DocumentsContract.renameDocument(resolver, uri(letter), "Post.txt"))
        assertEquals(mapOf("Post.txt" to letter), list(from))
        assertEquals(uri(letter), DocumentsContract.moveDocument(resolver, uri(letter), uri(from), uri(to)))
        assertEquals(mapOf("Post.txt" to letter), list(to))
        assertTrue(list(from).isEmpty())
        if (Build.VERSION.SDK_INT >= 29) {
            assertTrue(DocumentsContract.isChildDocument(resolver, uri(to), uri(letter)))
            assertFalse(DocumentsContract.isChildDocument(resolver, uri(from), uri(letter)))
        }
        eventually(30) { server("/To/Post.txt").contentEquals("hello".toByteArray()) && server("/From/Letter.txt") == null }

        assertTrue(DocumentsContract.deleteDocument(resolver, uri(letter)))
        assertTrue(DocumentsContract.deleteDocument(resolver, uri(from)))
        assertTrue(runCatching { open(letter) }.exceptionOrNull() is FileNotFoundException)
        assertFalse(list(top).containsKey("From"))
        eventually(30) { server("/To/Post.txt") == null && server("/From") == null }
    }

    @Test
    fun workGoesOnWhileTheServerIsSilent() {
        val folder = create(top, Document.MIME_TYPE_DIR, "On the train")
        control("silent")
        val start = SystemClock.elapsedRealtime()
        val note = within(20) { create(folder, "text/plain", "Note.txt").also { write(it, "wt", "written on the train") } }
        Log.i(TAG, "writing without a server took ${SystemClock.elapsedRealtime() - start} ms")
        assertEquals("written on the train", String(read(note)))
        control("back")
        val back = SystemClock.elapsedRealtime()
        eventually(90) { server("/On the train/Note.txt").contentEquals("written on the train".toByteArray()) }
        Log.i(TAG, "the server had it ${SystemClock.elapsedRealtime() - back} ms after it was back")
    }

    @Test
    fun aSearchFindsWhatIsKnownWithoutTheServer() {
        val deep = mapOf("Deep.txt" to find(find(top, "Notes"), "Deep.txt"))
        control("silent")
        val search = DocumentsContract.buildSearchDocumentsUri(authority, top.substringBefore('/'), "DEEP")
        // Android 8 and 9 take the text from the address, newer ones from the arguments.
        val arguments = Bundle().apply { putString(DocumentsContract.QUERY_ARG_DISPLAY_NAME, "DEEP") }
        assertEquals(deep, documents(search, arguments))
    }

    @Test
    fun aFileThatWasOpenedIsRecent() {
        val deep = mapOf("Deep.txt" to find(find(top, "Notes"), "Deep.txt"))
        val recent = DocumentsContract.buildRecentDocumentsUri(authority, top.substringBefore('/'))
        assertTrue(documents(recent).isEmpty())
        read(deep.values.single())
        assertEquals(deep, documents(recent))
    }

    /** Nobody asks for a file after the crash. Only the job starts Mountli again. */
    @Test
    fun aChangeIsSentEvenIfTheAppIsKilledFirst() {
        val note = create(top, "text/plain", "Killed.txt")
        eventually(30) { server("/Killed.txt")?.size == 0 }
        control("silent")
        write(note, "wt", "still there")
        // Until then, Android would end this test together with the provider.
        SystemClock.sleep(3_000)
        val before = process()?.pid
        crash()
        eventually(20) { process()?.pid != before }
        control("back")
        eventually(30) { "Running job" in shell("cmd jobscheduler run -f ${context.packageName} ${SendJob.ID}") }
        eventually(60) { server("/Killed.txt").contentEquals("still there".toByteArray()) }
        assertEquals("still there", String(read(note)))
        assertEquals(1, list(top).keys.count { it.startsWith("Killed") })
    }

    @Test
    fun aChangeWaitsForWifiIfSomebodyWantsThat() {
        // Not every device of these tests has both networks.
        assumeFalse(networks.isActiveNetworkMetered)
        top = newLocation(saveMoney = true)
        try {
            costs(true)
            val note = create(top, "text/plain", "Later.txt")
            write(note, "wt", "on the train")
            assertEquals("on the train", String(read(note)))
            // What somebody opens comes anyway.
            assertArrayEquals(server("/Notes/Deep.txt"), read(find(find(top, "Notes"), "Deep.txt")))
            SystemClock.sleep(5_000)
            assertNull(server("/Later.txt"))
        } finally {
            costs(false)
        }
        eventually(120) { server("/Later.txt").contentEquals("on the train".toByteArray()) }
    }

    /** The network stays the same, and only its price is different. Otherwise nobody reaches the server for a while. */
    private fun costs(money: Boolean) {
        val wifi = shell("cmd netpolicy list wifi-networks").lineSequence().first().substringBefore(';')
        Log.i(TAG, "\"$wifi\" costs money: $money ${shell("cmd netpolicy set metered-network $wifi $money")}")
        eventually(60) { networks.activeNetwork != null && networks.isActiveNetworkMetered == money }
    }

    private val networks get() = context.getSystemService(ConnectivityManager::class.java)

    /** Nobody uses the app for this. The camera has made a photo, and it is on the server a bit later. */
    @Test
    fun aPhotoOfTheCameraArrivesByItself() {
        val month = SimpleDateFormat("yyyy/MM", Locale.ROOT).format(Date())
        val photos = listOf("first", "second").map { "/sdcard/DCIM/Camera/Mountli-$it-${SystemClock.elapsedRealtime()}.png" }
        fun arrived(photo: String) = server("/From the phone/$month/${File(photo).name}")
        fun take(photo: String): ByteArray {
            shell("screencap -p $photo")
            // The camera does this as well.
            MediaScannerConnection.scanFile(context, arrayOf(photo), null, null)
            return bytes("cat $photo").also { assertTrue(it.size > 1_000) }
        }
        shell("mkdir -p /sdcard/DCIM/Camera")
        try {
            val first = take(photos[0])
            top = newLocation(photos = "/From the phone")
            if (!PhotoJob.allowed(context)) {
                SystemClock.sleep(3_000)
                assertFalse(list(top).containsKey("From the phone"))
                PhotoJob.permissions().forEach { shell("pm grant ${context.packageName} $it") }
                // The window tells the job about it. Here, a location that comes back does the same.
                for (paused in listOf(true, false)) {
                    engine("location.pause", JSONObject().put("id", top.substringBefore('/')).put("paused", paused))
                }
            }
            eventually(60) { arrived(photos[0]) != null }
            assertArrayEquals(first, arrived(photos[0]))
            val second = take(photos[1])
            val start = SystemClock.elapsedRealtime()
            eventually(150) { arrived(photos[1]) != null }
            Log.i(TAG, "the second photo was there after ${SystemClock.elapsedRealtime() - start} ms")
            assertArrayEquals(second, arrived(photos[1]))
            val folder = month.split('/').fold(find(top, "From the phone"), ::find)
            assertTrue(list(folder).keys.containsAll(photos.map { File(it).name }))
        } finally {
            photos.forEach { shell("rm -f $it") }
        }
    }

    @Test
    fun aReadOnlyLocationRefusesEveryChange() {
        top = newLocation(readOnly = true)
        val notes = find(top, "Notes")
        val file = find(notes, "Deep.txt")
        assertEquals(0, number(DocumentsContract.buildRootsUri(authority), Root.COLUMN_FLAGS) and Root.FLAG_SUPPORTS_CREATE)
        for (document in listOf(top, notes, file)) assertEquals(0, number(uri(document), Document.COLUMN_FLAGS))
        val attempts = listOf(
            { create(top, "text/plain", "No.txt") },
            { open(file, "w").close() },
            { DocumentsContract.renameDocument(resolver, uri(file), "No.txt") },
            { DocumentsContract.deleteDocument(resolver, uri(file)) },
        )
        for (attempt in attempts) assertTrue(runCatching(attempt).exceptionOrNull() is FileNotFoundException)
        assertArrayEquals(server("/Notes/Deep.txt"), read(file))
        assertNull(server("/No.txt"))
    }

    @Test
    fun whoeverLooksAtAFolderHearsAboutChanges() {
        val (files, roots) = CountDownLatch(1) to CountDownLatch(1)
        val observers = mapOf(DocumentsContract.buildChildDocumentsUri(authority, top) to files, DocumentsContract.buildRootsUri(authority) to roots)
            .map { (uri, latch) ->
                object : ContentObserver(null) {
                    override fun onChange(selfChange: Boolean) = latch.countDown()
                }.also { resolver.registerContentObserver(uri, false, it) }
            }
        create(top, "text/plain", "Heard.txt")
        assertTrue(files.await(5, TimeUnit.SECONDS))
        engine("location.pause", JSONObject().put("id", top.substringBefore('/')).put("paused", true))
        assertTrue(roots.await(5, TimeUnit.SECONDS))
        observers.forEach(resolver::unregisterContentObserver)
    }

    /** One location, and no files from an earlier test on this device. */
    private fun newLocation(readOnly: Boolean = false, saveMoney: Boolean = false, photos: String = ""): String {
        val known = engine("overview").getJSONArray("locations")
        for (place in 0..<known.length()) {
            engine("location.remove", JSONObject().put("id", known.getJSONObject(place).getString("id")).put("force", true))
        }
        val form = JSONObject()
            .put("name", "Test")
            .put("provider", "webdav")
            .put("options", JSONObject().put("address", SERVER))
            .put("readOnly", readOnly)
            .put("saveMoney", saveMoney)
            .put("photos", photos)
        engine("location.add", JSONObject().put("form", form))
        return provider { provider ->
            val columns = arrayOf(Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_SUMMARY)
            checkNotNull(provider.query(DocumentsContract.buildRootsUri(authority), columns, null, null, null)).use {
                assertTrue(it.count == 1 && it.moveToFirst())
                assertEquals("Test" to "WebDAV", it.getString(1) to it.getString(2))
                it.getString(0)
            }
        }
    }

    private fun engine(call: String, params: JSONObject = JSONObject()): JSONObject {
        val client = resolver.acquireUnstableContentProviderClient("${context.packageName}.calls")
        return JSONObject(checkNotNull(client).use { checkNotNull(it.call(call, params.toString(), null)?.getString("answer")) })
    }

    /** "Unstable", because Android otherwise ends this test together with the provider. */
    private fun <T> provider(work: (ContentProviderClient) -> T): T =
        checkNotNull(resolver.acquireUnstableContentProviderClient(authority)).use(work)

    private fun uri(id: String): Uri = DocumentsContract.buildDocumentUri(authority, id)

    /** The name and the document id of everything in a folder. */
    private fun list(folder: String): Map<String, String> =
        documents(DocumentsContract.buildChildDocumentsUri(authority, folder))

    private fun documents(uri: Uri, arguments: Bundle? = null): Map<String, String> = provider { provider ->
        val columns = arrayOf(Document.COLUMN_DISPLAY_NAME, Document.COLUMN_DOCUMENT_ID)
        checkNotNull(provider.query(uri, columns, arguments, null)).use {
            buildMap { while (it.moveToNext()) put(it.getString(0), it.getString(1)) }
        }
    }

    private fun find(folder: String, name: String): String = checkNotNull(list(folder)[name]) { "$name is missing" }

    private fun number(uri: Uri, column: String): Int = provider { provider ->
        checkNotNull(provider.query(uri, arrayOf(column), null, null, null)).use {
            assertTrue(it.moveToFirst())
            it.getInt(0)
        }
    }

    private fun create(folder: String, type: String, name: String): String =
        DocumentsContract.getDocumentId(DocumentsContract.createDocument(resolver, uri(folder), type, name))

    private fun open(id: String, mode: String = "r"): ParcelFileDescriptor =
        provider { provider -> checkNotNull(provider.openFile(uri(id), mode)) }

    private fun write(id: String, mode: String, text: String) =
        ParcelFileDescriptor.AutoCloseOutputStream(open(id, mode)).use { it.write(text.toByteArray()) }

    private fun read(id: String): ByteArray = ParcelFileDescriptor.AutoCloseInputStream(open(id)).use { it.readBytes() }

    private fun readToEnd(file: ParcelFileDescriptor, piece: ByteArray) {
        do { val count = Os.read(file.fileDescriptor, piece, 0, piece.size) } while (count > 0)
    }

    private fun process(): ActivityManager.RunningAppProcessInfo? =
        context.getSystemService(ActivityManager::class.java).runningAppProcesses.find { it.processName.endsWith(":files") }

    /** Ends the process with the engine, as Android does when it needs the memory. */
    private fun crash() = Process.killProcess(checkNotNull(process()).pid)

    private fun shell(command: String): String = String(bytes(command))

    private fun bytes(command: String): ByteArray =
        ParcelFileDescriptor.AutoCloseInputStream(instrumentation.uiAutomation.executeShellCommand(command))
            .use { it.readBytes() }

    /** Does the work on another thread, so that a hanging system fails the test instead of stopping it. */
    private fun <T> within(seconds: Long, work: () -> T): T =
        Executors.newSingleThreadExecutor().submit(work).get(seconds, TimeUnit.SECONDS)

    private fun eventually(seconds: Long, fits: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + seconds * 1_000
        while (!fits()) {
            if (SystemClock.elapsedRealtime() > end) throw AssertionError("not within $seconds s: ${engine("overview")}")
            SystemClock.sleep(200)
        }
    }

    private fun asked(): List<LongRange> =
        get("/control/asked?path=${Uri.encode("/$BIG")}").lines().filter { it.isNotEmpty() }.map { line ->
            line.split('-').let { (start, end) -> start.toLong()..<end.toLong() }
        }

    private fun control(what: String) {
        val connection = URL("$SERVER/control/$what").openConnection() as HttpURLConnection
        connection.requestMethod = "POST"
        assertEquals(200, connection.responseCode)
    }

    private fun get(path: String): String = URL(SERVER + path).readText()

    private fun checksum(path: String): String? = server("/control/sha256?path=${Uri.encode(path)}", plain = true)?.let(::String)

    /** What the server really has, without Mountli in between. */
    private fun server(path: String, plain: Boolean = false): ByteArray? = try {
        URL(SERVER + if (plain) path else Uri.encode(path, "/")).readBytes()
    } catch (_: FileNotFoundException) {
        null
    }

    private fun text(sum: MessageDigest): String = sum.digest().joinToString("") { "%02x".format(it) }

    private companion object {
        const val TAG = "mountli-proof"

        /** The computer that runs the emulator. */
        const val SERVER = "http://10.0.2.2:8718"
        const val BIG = "Big film.mov"
        const val SIZE = 1L shl 30
    }
}
