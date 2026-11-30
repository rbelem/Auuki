//! Export the finished FIT file through the host's save dialog.
//!
//! The service owns the activity; this module only copies its bytes to the file the rider
//! chose. On Android Rune turns `Tx::pick_save_file` into a Storage Access Framework
//! `ACTION_CREATE_DOCUMENT` intent, so the app needs no FileProvider and no broad storage
//! permission. Desktop hosts show their native save dialog through the same call.
//!
//! The activity path is private to the app. It is read here and never rendered, logged, or
//! handed to the picker as a starting directory.

use std::io;
use std::path::Path;

use rune::{FileDialogOptions, FileHandle, FileHandleResult, Tx};

use crate::State;

/// Suggested file name for the rider's activity.
pub const FILE_NAME: &str = "auuki-activity.fit";

/// Registered MIME type for a FIT activity file. Android maps the save request's filter to
/// this type, so the picker names the document `.fit` instead of an opaque blob.
pub const MIME_TYPE: &str = "application/vnd.garmin.fit";

const FILTER_NAME: &str = "FIT activity";

/// What the last save attempt did, for the bottom bar's status line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SaveStatus {
    /// No attempt since the activity changed (the bar shows the ride name).
    #[default]
    Idle,
    /// The host wrote the file.
    Saved,
    /// The host refused the picker or the write failed.
    Failed,
}

/// The save dialog the rider sees: a familiar file name, a FIT filter, and no starting
/// directory, so the private path never reaches the picker.
pub(crate) fn save_options() -> FileDialogOptions {
    FileDialogOptions {
        title: "Save FIT activity".to_owned(),
        file_name: Some(FILE_NAME.to_owned()),
        ..FileDialogOptions::default()
    }
    .filter(FILTER_NAME, &[MIME_TYPE])
}

/// Open the host's save dialog for the service's finished activity.
///
/// Cancellation is a normal answer: it returns no handle, changes no state, and leaves the
/// private copy untouched.
pub(crate) fn request_save(s: &mut State, tx: &mut Tx) {
    let Some(source) = s.session().activity.clone() else {
        return;
    };
    request_save_from(s, tx, source);
}

/// Save one activity's private FIT file through the host's save dialog. The history list
/// uses this for a ride that is no longer the last finished one.
pub(crate) fn request_save_from(s: &mut State, tx: &mut Tx, source: std::path::PathBuf) {
    s.save_status = SaveStatus::Idle;
    tx.pick_save_file(save_options(), move |s: &mut State, answer, _tx| {
        s.save_status = save_answer(&source, answer);
    });
}

/// Apply the picker's answer: copy the finished FIT to the chosen file, or report why not.
pub(crate) fn save_answer(source: &Path, answer: FileHandleResult) -> SaveStatus {
    match answer {
        Ok(None) => SaveStatus::Idle,
        Ok(Some(handle)) => match copy_to(&handle, source) {
            Ok(()) => SaveStatus::Saved,
            Err(_) => SaveStatus::Failed,
        },
        Err(_) => SaveStatus::Failed,
    }
}

/// Copy the activity's bytes unchanged. A shared or saved file therefore has the same
/// header and CRCs the service wrote.
fn copy_to(handle: &FileHandle, source: &Path) -> io::Result<()> {
    let bytes = std::fs::read(source)?;
    handle.write_bytes(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::FileHandleProvider;

    fn valid_fit() -> Vec<u8> {
        auuki_fit::FitWriter::new().finish()
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("auuki-ui-export-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join(FILE_NAME)
    }

    #[test]
    fn the_save_dialog_offers_a_fit_name_and_mime_type() {
        let options = save_options();

        assert_eq!(options.title, "Save FIT activity");
        assert_eq!(options.file_name.as_deref(), Some(FILE_NAME));
        assert_eq!(
            options.directory, None,
            "the private directory must not be offered"
        );
        assert_eq!(
            options.filters,
            vec![(FILTER_NAME.to_owned(), vec![MIME_TYPE.to_owned()])]
        );
    }

    #[test]
    fn saving_copies_the_bytes_and_keeps_the_fit_valid() {
        let source = scratch("saved");
        let bytes = valid_fit();
        std::fs::write(&source, &bytes).expect("activity");
        let target = FileHandle::from_bytes(FILE_NAME, Vec::new());

        assert_eq!(
            save_answer(&source, Ok(Some(target.clone()))),
            SaveStatus::Saved
        );

        let saved = target.read_bytes().expect("saved bytes");
        assert_eq!(saved, bytes, "the copy must be byte-for-byte");
        auuki_fit::verify(&saved).expect("header and CRCs survived the copy");
        std::fs::remove_dir_all(source.parent().expect("parent")).ok();
    }

    #[test]
    fn cancelling_the_picker_leaves_the_activity_untouched() {
        let source = scratch("cancelled");
        let bytes = valid_fit();
        std::fs::write(&source, &bytes).expect("activity");

        assert_eq!(save_answer(&source, Ok(None)), SaveStatus::Idle);
        assert_eq!(std::fs::read(&source).expect("activity"), bytes);
        std::fs::remove_dir_all(source.parent().expect("parent")).ok();
    }

    #[test]
    fn a_write_failure_is_reported_and_the_private_copy_stays() {
        struct ReadOnly;
        impl FileHandleProvider for ReadOnly {
            fn reader(&self) -> io::Result<Box<dyn std::io::Read + Send>> {
                Ok(Box::new(io::Cursor::new(Vec::new())))
            }
        }

        let source = scratch("failed");
        let bytes = valid_fit();
        std::fs::write(&source, &bytes).expect("activity");
        let target = FileHandle::from_provider(FILE_NAME, ReadOnly);

        assert_eq!(save_answer(&source, Ok(Some(target))), SaveStatus::Failed);
        assert_eq!(std::fs::read(&source).expect("activity"), bytes);
        std::fs::remove_dir_all(source.parent().expect("parent")).ok();
    }
}
