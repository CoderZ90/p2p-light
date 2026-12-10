use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOutcome {
    Sent,
    Skipped,
    Failed,
    Unconfirmed,
}

impl FileOutcome {
    pub fn delivered(self) -> bool {
        matches!(self, Self::Sent | Self::Skipped)
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SendResult {
    Sent,
    Canceled,
    CancellationUnconfirmed,
    Batch { files: Vec<FileOutcome> },
}

// A positive receipt can recover a lost response. A negative receipt is
// definitive only once the receiver has stopped accepting files for this offer.
pub(super) fn merge_receipt(files: &mut [FileOutcome], receipt: &[bool], stopped: bool) {
    if files.len() != receipt.len() {
        return;
    }
    for (file, &saved) in files.iter_mut().zip(receipt) {
        if file.delivered() {
            continue;
        }
        if saved {
            *file = FileOutcome::Sent;
        } else if stopped {
            *file = FileOutcome::Failed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{merge_receipt, FileOutcome::*};

    #[test]
    fn preserves_confirmed_and_skipped_files_when_reconciling_receipts() {
        let mut files = [Skipped, Sent, Unconfirmed, Unconfirmed];
        merge_receipt(&mut files, &[true, false, true, false], false);
        assert_eq!(files, [Skipped, Sent, Sent, Unconfirmed]);
        merge_receipt(&mut files, &[true, true, true, false], true);
        assert_eq!(files, [Skipped, Sent, Sent, Failed]);
    }

    #[test]
    fn rejects_a_receipt_for_the_wrong_batch_size() {
        let mut files = [Unconfirmed, Unconfirmed];
        merge_receipt(&mut files, &[true], true);
        assert_eq!(files, [Unconfirmed, Unconfirmed]);
    }
}
