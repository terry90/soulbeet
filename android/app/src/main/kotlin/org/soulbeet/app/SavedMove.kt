package org.soulbeet.app

import android.content.Context
import android.content.SharedPreferences

/** The open move on disk. Android may end the app before the other device has answered. */
internal class SavedMove(context: Context?) {
    private val saved = context?.getSharedPreferences("open_move", Context.MODE_PRIVATE)

    fun write(move: DeviceMove?) {
        val edit = saved?.edit()?.clear() ?: return
        move?.let {
            edit.putString("id", it.id)
                .putEnd("from", it.from)
                .putEnd("to", it.to)
                .putString("song", it.songId)
                .putString("title", it.title)
                .putBoolean("playing", it.playing)
                .putLong("position", it.positionMs.toLong())
                .putLong("asked", it.askedAtMs.toLong())
                .putBoolean("moving", it.isMoving)
                .putStringSet("earlier", it.earlier.toSet())
                .putBoolean("passed_on", it.passedOn)
                .putString("later", it.later)
        }
        edit.apply()
    }

    fun read(): DeviceMove? = try {
        saved?.let(::readMove)
    } catch (_: ClassCastException) {
        null
    }

    private fun readMove(saved: SharedPreferences): DeviceMove? {
        return DeviceMove(
            id = saved.getString("id", null) ?: return null,
            from = saved.getEnd("from"),
            to = saved.getEnd("to"),
            songId = saved.getString("song", null),
            title = saved.getString("title", null),
            playing = saved.getBoolean("playing", false),
            positionMs = saved.getLong("position", 0L).toULong(),
            askedAtMs = saved.getLong("asked", 0L).toULong(),
            isMoving = saved.getBoolean("moving", false),
            earlier = saved.getStringSet("earlier", null).orEmpty().toList(),
            passedOn = saved.getBoolean("passed_on", false),
            later = saved.getString("later", null),
        )
    }

    private fun SharedPreferences.Editor.putEnd(key: String, end: MoveEnd?) =
        putString(key, end?.deviceId).putString("${key}_name", end?.name)

    private fun SharedPreferences.getEnd(key: String): MoveEnd? =
        getString(key, null)?.let { MoveEnd(it, getString("${key}_name", null).orEmpty()) }
}
