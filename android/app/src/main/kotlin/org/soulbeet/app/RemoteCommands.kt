package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.corebindings.CoreClient

/** Sends the commands for other devices one after the other, in the order of the presses. */
internal class RemoteCommands(
    scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val core: () -> CoreClient?,
) {
    private class Batch(val deviceId: String, val commands: List<FfiConnectCommand>) {
        val sent = CompletableDeferred<Boolean>()
    }

    private val line = Channel<Batch>(Channel.UNLIMITED)

    init {
        scope.launch {
            try {
                for (batch in line) batch.sent.complete(send(batch))
            } finally {
                line.close()
                while (true) (line.tryReceive().getOrNull() ?: break).sent.complete(false)
            }
        }
    }

    /** False when a command could not be sent. The ones behind it in its batch are left out then. */
    fun send(deviceId: String, commands: List<FfiConnectCommand>): Deferred<Boolean> {
        val batch = Batch(deviceId, commands)
        if (line.trySend(batch).isFailure) batch.sent.complete(false)
        return batch.sent
    }

    private suspend fun send(batch: Batch): Boolean = runCatching {
        withContext(dispatcher()) {
            val core = checkNotNull(core())
            for (command in batch.commands) core.connectSendCommand(batch.deviceId, command)
        }
    }.isSuccess
}
