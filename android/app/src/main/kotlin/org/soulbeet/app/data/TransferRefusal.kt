package org.soulbeet.app.data

import org.soulbeet.app.AppUiState
import org.soulbeet.core.FfiCheckOffer
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState

enum class TransferRequest { STOP, FIND_MATCHES, IMPORT, CHECK_LIBRARY }

/** Why the server refused what was asked about a download. */
data class TransferRefusal(val asked: TransferRequest, val reason: String) {
    /** Whether the row, or the song on it, still offers it. Otherwise it says itself how that went. */
    private fun isAbout(item: FfiTransferItem, group: FfiTransferGroup): Boolean = when (asked) {
        TransferRequest.STOP -> item.canCancel
        TransferRequest.FIND_MATCHES -> item.item == group.keptItem
        TransferRequest.IMPORT -> item.item == group.keptItem || FfiTransferAction.TRY_AGAIN in item.menu
        TransferRequest.CHECK_LIBRARY -> item.state == FfiTransferState.NEEDS_ATTENTION &&
            (group.check?.offer == FfiCheckOffer.READY || group.check?.offer == FfiCheckOffer.ASKED)
    }

    companion object {
        /** Those that are still to be read on [group] or its songs, from [refusals] by item. */
        fun allOf(group: FfiTransferGroup, refusals: Map<String, TransferRefusal>): Map<String, TransferRefusal> =
            group.items.mapNotNull { item ->
                refusals[item.item]?.takeIf { it.isAbout(item, group) }?.let { item.item to it }
            }.toMap()
    }
}

/** A download that starts over starts without the reasons of the last one. */
internal fun AppUiState.withTransfers(snapshot: FfiTransferSnapshot?): AppUiState {
    // While the connection is down, the list says nothing about a download.
    if (snapshot?.connected != true || transferRefusals.isEmpty()) return copy(transferSnapshot = snapshot)
    val left = snapshot.groups.fold(emptyMap<String, TransferRefusal>()) { left, group ->
        left + TransferRefusal.allOf(group, transferRefusals)
    }
    return copy(transferSnapshot = snapshot, transferRefusals = left)
}
