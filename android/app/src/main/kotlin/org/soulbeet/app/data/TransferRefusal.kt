package org.soulbeet.app.data

import org.soulbeet.app.AppUiState
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSnapshot

enum class TransferRequest { STOP, FIND_MATCHES, IMPORT }

/** Why the server refused what was asked about a download. */
data class TransferRefusal(val asked: TransferRequest, val reason: String) {
    /** Whether the row still offers it. Otherwise it says itself how that went. */
    private fun isAbout(item: FfiTransferItem, group: FfiTransferGroup): Boolean = when (asked) {
        TransferRequest.STOP -> item.canCancel
        TransferRequest.FIND_MATCHES, TransferRequest.IMPORT -> item.item == group.keptItem
    }

    companion object {
        /** The one to read on the row of [group], from [refusals] by item. */
        fun of(group: FfiTransferGroup, refusals: Map<String, TransferRefusal>): TransferRefusal? =
            group.items.firstNotNullOfOrNull { item -> refusals[item.item]?.takeIf { it.isAbout(item, group) } }
    }
}

/** A download that starts over starts without the reasons of the last one. */
internal fun AppUiState.withTransfers(snapshot: FfiTransferSnapshot?): AppUiState {
    // While the connection is down, the list says nothing about a download.
    if (snapshot?.connected != true || transferRefusals.isEmpty()) return copy(transferSnapshot = snapshot)
    return copy(transferSnapshot = snapshot, transferRefusals = snapshot.stillAsked(transferRefusals))
}

/** Only a row that still offers what was asked gets the reason. */
internal fun AppUiState.withRefusal(items: Collection<String>, refusal: TransferRefusal): AppUiState {
    val shown = transferSnapshot?.takeIf { it.connected } ?: return this
    return copy(transferRefusals = transferRefusals + shown.stillAsked(items.associateWith { refusal }))
}

/** Whether a card in sight says why [items] were refused. */
internal fun AppUiState.says(items: Collection<String>, refusal: TransferRefusal): Boolean =
    showTransfersSheet && transferSnapshot?.connected == true && items.any { transferRefusals[it] == refusal }

private fun FfiTransferSnapshot.stillAsked(refusals: Map<String, TransferRefusal>) =
    refusals.filter { (item, refusal) -> groups.any { TransferRefusal.of(it, mapOf(item to refusal)) != null } }
