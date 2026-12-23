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

/**
 * A download that starts over starts without the reasons and the choices of the last one. One that
 * is only not on the list keeps them.
 */
internal fun AppUiState.withTransfers(snapshot: FfiTransferSnapshot?): AppUiState {
    // While the connection is down, the list says nothing about a download.
    if (snapshot?.connected != true || transferRefusals.isEmpty() && matchPickers.isEmpty()) {
        return copy(transferSnapshot = snapshot)
    }
    val left = snapshot.groups.fold(emptyMap<String, TransferRefusal>()) { left, group ->
        left + TransferRefusal.allOf(group, transferRefusals)
    }
    val rows = snapshot.groups.flatMap { group -> group.items.filter { it.item != group.keptItem } }
        .associateBy { it.item }
    return copy(
        transferSnapshot = snapshot,
        transferRefusals = left,
        matchPickers = matchPickers
            .filterKeys { rows[it]?.state !in OVER_OR_NEW }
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
