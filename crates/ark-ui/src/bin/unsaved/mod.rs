//! Shared unsaved-changes prompt and decision logic for the visual designers.

use ark_win::HWND;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsavedAnswer {
    Yes,
    No,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsavedAction {
    Proceed,
    Save,
    SaveAs,
    Stay,
}

pub fn answer_from_box(button: i32) -> UnsavedAnswer {
    match button {
        6 => UnsavedAnswer::Yes,
        7 => UnsavedAnswer::No,
        _ => UnsavedAnswer::Cancel,
    }
}

pub fn decide_unsaved(dirty: bool, answer: UnsavedAnswer, disk_backed: bool) -> UnsavedAction {
    if !dirty {
        return UnsavedAction::Proceed;
    }
    match answer {
        UnsavedAnswer::Yes if disk_backed => UnsavedAction::Save,
        UnsavedAnswer::Yes => UnsavedAction::SaveAs,
        UnsavedAnswer::No => UnsavedAction::Proceed,
        UnsavedAnswer::Cancel => UnsavedAction::Stay,
    }
}

pub fn unsaved_prompt(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    format!("Save changes to {name}?")
}

pub fn ask_unsaved(owner: HWND, path: &Path, title: &str) -> UnsavedAnswer {
    let message = ark_win::wide(&unsaved_prompt(path));
    let title = ark_win::wide(title);
    let result = unsafe {
        ark_win::MessageBoxW(
            owner,
            message.as_ptr(),
            title.as_ptr(),
            0x3 | 0x30, // MB_YESNOCANCEL | MB_ICONWARNING
        )
    };
    answer_from_box(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_decision_follows_answer_and_disk_state() {
        use UnsavedAction::*;
        assert_eq!(decide_unsaved(false, UnsavedAnswer::Yes, false), Proceed);
        assert_eq!(decide_unsaved(true, UnsavedAnswer::Yes, true), Save);
        assert_eq!(decide_unsaved(true, UnsavedAnswer::Yes, false), SaveAs);
        assert_eq!(decide_unsaved(true, UnsavedAnswer::No, true), Proceed);
        assert_eq!(decide_unsaved(true, UnsavedAnswer::Cancel, true), Stay);
    }

    #[test]
    fn message_box_answers_map_to_yes_no_cancel() {
        assert_eq!(answer_from_box(6), UnsavedAnswer::Yes);
        assert_eq!(answer_from_box(7), UnsavedAnswer::No);
        assert_eq!(answer_from_box(2), UnsavedAnswer::Cancel);
        assert_eq!(answer_from_box(0), UnsavedAnswer::Cancel);
    }

    #[test]
    fn prompt_uses_file_name() {
        assert_eq!(
            unsaved_prompt(Path::new(r"C:\skins\ocean.arkskin")),
            "Save changes to ocean.arkskin?"
        );
        assert_eq!(
            unsaved_prompt(Path::new("new.arkskin")),
            "Save changes to new.arkskin?"
        );
    }
}
