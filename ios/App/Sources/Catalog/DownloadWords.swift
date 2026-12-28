import SoulbeetCore

/// Why a song did not come. The words of Soulbeet.
func failureText(code: String, _ problem: FfiTransferProblem) -> String {
    problem == .downloadFailed ? text(ofCode: code) ?? problemText(problem) : problemText(problem)
}

/// The words for a song would be wrong here when nobody has it.
func albumFailureText(code: String, _ problem: FfiTransferProblem) -> String {
    problem == .notFound ? "No matching files were found." : failureText(code: code, problem)
}

func text(ofCode code: String) -> String? {
    switch code {
    case "invalid_input": "Invalid input."
    case "unknown_handle": "The requested item reference is unknown."
    case "expired_handle": "This reference has expired. Start the action again."
    case "permission_not_granted": "Permission has not been granted for this action."
    case "folder_required": "Set up a music library folder first."
    case "rate_limited": "Too many requests. Please wait a moment and try again."
    case "backend_not_configured": "The download backend is not configured."
    case "backend_unreachable": "Could not reach the download backend."
    case "backend_response_unreadable": "The download backend returned an unexpected response."
    case "settings_unreadable": "Soulbeet could not read its settings database."
    case "search_lost": "The active search was lost on the backend. Run the search again."
    case "search_timeout": "The search timed out before finishing."
    case "search_rate_limited": "Search is temporarily rate-limited. Wait a moment and retry."
    case "already_in_flight_other_user": "Another household member is already downloading this release."
    case "already_in_flight_other_folder": "This release is already being downloaded into another folder."
    case "slskd_too_old": "Your slskd version is too old. Please upgrade slskd."
    case "import_target_unwritable": "The target library folder is not writable."
    case "enqueue_failed": "Could not queue the download with the backend."
    default: nil
    }
}

/// Why asking for a download did not work.
func requestFailureText(_ error: any Error, isAlbum: Bool) -> String {
    let words = isAlbum ? albumFailureText : failureText
    switch error {
    case let refusal as DownloadRefused: return words(refusal.code, refusal.problem)
    case FfiError.DownloadRefused(let code, let problem): return words(code, problem)
    default: return plainText(error)
    }
}
