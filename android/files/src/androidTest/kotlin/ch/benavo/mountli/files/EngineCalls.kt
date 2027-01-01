package ch.benavo.mountli.files

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.net.Uri
import android.os.Bundle
import uniffi.mountli_ffi.Failure

/** Passes calls on to the engine, as the window of the app does. The tests run in another process than the engine. */
class EngineCalls : ContentProvider() {
    override fun onCreate(): Boolean = true

    override fun call(method: String, arg: String?, extras: Bundle?): Bundle = try {
        Bundle().apply { putString("answer", Mountli.device(context!!).call(method, arg!!)) }
    } catch (failure: Failure) {
        throw IllegalStateException("$method: ${failure.javaClass.simpleName}")
    }

    override fun query(uri: Uri, columns: Array<String>?, where: String?, values: Array<String>?, order: String?): Cursor? =
        null

    override fun getType(uri: Uri): String? = null

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null

    override fun delete(uri: Uri, where: String?, values: Array<String>?): Int = 0

    override fun update(uri: Uri, new: ContentValues?, where: String?, values: Array<String>?): Int = 0
}
