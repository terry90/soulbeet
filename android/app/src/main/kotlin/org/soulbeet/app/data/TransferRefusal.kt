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
    // An old list says nothing about how a download goes now.
    if (snapshot?.freshness?.allowsChanges != true || transferRefusals.isEmpty()) return copy(transferSnapshot = snapshot)
    return copy(transferSnapshot = snapshot, transferRefusals = snapshot.stillAsked(transferRefusals))
}

/** Only a row that still offers what was asked gets the reason. */
internal fun AppUiState.withRefusal(items: Collection<String>, refusal: TransferRefusal): AppUiState {
    val shown = transferSnapshot?.takeIf { it.freshness.allowsChanges } ?: return this
    return copy(transferRefusals = transferRefusals + shown.stillAsked(items.associateWith { refusal }))
}

/** Whether a card in sight says why [items] were refused. */
internal fun AppUiState.says(items: Collection<String>, refusal: TransferRefusal): Boolean =
    showTransfersSheet && transferSnapshot?.freshness?.allowsChanges == true && items.any { transferRefusals[it] == refusal }

private fun FfiTransferSnapshot.stillAsked(refusals: Map<String, TransferRefusal>) =
    groups.fold(emptyMap<String, TransferRefusal>()) { left, group -> left + TransferRefusal.allOf(group, refusals) }
