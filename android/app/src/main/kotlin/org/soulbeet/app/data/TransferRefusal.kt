package org.soulbeet.app.data

import org.soulbeet.app.AppUiState
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState

enum class TransferRequest { STOP, FIND_MATCHES, IMPORT }

/** Why the server refused what was asked about a download. */
data class TransferRefusal(val asked: TransferRequest, val reason: String) {
    /** Whether the row still offers it. Otherwise it says itself how that went. */
    private fun isAbout(item: FfiTransferItem, group: FfiTransferGroup): Boolean = when (asked) {
        TransferRequest.STOP -> item.canCancel
        TransferRequest.FIND_MATCHES, TransferRequest.IMPORT -> item.item == group.keptItem
    }

    companion object {
        /** The first one to read on the row of [group] about one of [asked], from [refusals] by item. */
        fun of(
            group: FfiTransferGroup,
            refusals: Map<String, TransferRefusal>,
            asked: Set<TransferRequest> = TransferRequest.entries.toSet(),
        ): TransferRefusal? = group.items.firstNotNullOfOrNull { item ->
            refusals[item.item]?.takeIf { it.asked in asked && it.isAbout(item, group) }
        }
    }
}

/**
 * A download that starts over starts without the reasons and the choices of the last one. One that
 * is only not on the list keeps them.
 */
internal fun AppUiState.withTransfers(snapshot: FfiTransferSnapshot?): AppUiState {
    // While the connection is down, the list says nothing about a download.
    if (snapshot?.connected != true || transferRefusals.isEmpty() && matchPickers.isEmpty()) {
        return copy(transferSnapshot = snapshot)
    }
    val left = transferRefusals.filter { (item, refusal) ->
        snapshot.groups.any { TransferRefusal.of(it, mapOf(item to refusal)) != null }
    }
    val rows = snapshot.groups.flatMap { group -> group.items.filter { it.item != group.keptItem } }
        .associateBy { it.item }
    // An import the server took left its row, or came back to it.
    val answered = rows.keys + snapshot.groups.filter { !it.importSent }.mapNotNull { it.keptItem }
    return copy(
        transferSnapshot = snapshot,
        transferRefusals = left,
        matchPickers = matchPickers
            .filter { (item, picker) ->
                rows[item]?.state !in OVER_OR_NEW && !(picker.draft?.isSent == true && item in answered)
            }
            .mapValues { (item, picker) -> if (item in rows) picker.copy(isOpen = false) else picker },
    )
}

/** An import on its way can still come back, so its choices are of use until then. */
private val OVER_OR_NEW = setOf(
    FfiTransferState.QUEUED,
    FfiTransferState.DOWNLOADING,
    FfiTransferState.IN_LIBRARY,
    FfiTransferState.CANCELLED,
)
