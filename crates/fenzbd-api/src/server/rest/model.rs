//! Enums and small types shared by several native API resources.

use fenzbd_core::{JobStatus, PostProcessing, Priority};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Queue priority of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum JobPriorityValue {
    /// Use the category's priority (only when adding).
    Default,
    /// Download now, even when paused.
    Force,
    /// High.
    High,
    /// Normal.
    Normal,
    /// Low.
    Low,
    /// Paused.
    Paused,
}

impl From<Priority> for JobPriorityValue {
    fn from(p: Priority) -> Self {
        match p {
            Priority::Default => Self::Default,
            Priority::Force | Priority::Repair => Self::Force,
            Priority::High => Self::High,
            Priority::Normal => Self::Normal,
            Priority::Low => Self::Low,
            Priority::Paused | Priority::Stop => Self::Paused,
        }
    }
}

impl From<JobPriorityValue> for Priority {
    fn from(p: JobPriorityValue) -> Self {
        match p {
            JobPriorityValue::Default => Self::Default,
            JobPriorityValue::Force => Self::Force,
            JobPriorityValue::High => Self::High,
            JobPriorityValue::Normal => Self::Normal,
            JobPriorityValue::Low => Self::Low,
            JobPriorityValue::Paused => Self::Paused,
        }
    }
}

/// What happens after download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum PostProcessingValue {
    /// Download only.
    None,
    /// Verify and repair.
    Repair,
    /// Repair and unpack.
    Unpack,
    /// Repair, unpack and delete the archives.
    Delete,
}

impl From<PostProcessing> for PostProcessingValue {
    fn from(p: PostProcessing) -> Self {
        match p {
            PostProcessing::Nothing => Self::None,
            PostProcessing::Repair => Self::Repair,
            PostProcessing::Unpack => Self::Unpack,
            PostProcessing::Delete => Self::Delete,
        }
    }
}

impl From<PostProcessingValue> for PostProcessing {
    fn from(p: PostProcessingValue) -> Self {
        match p {
            PostProcessingValue::None => Self::Nothing,
            PostProcessingValue::Repair => Self::Repair,
            PostProcessingValue::Unpack => Self::Unpack,
            PostProcessingValue::Delete => Self::Delete,
        }
    }
}

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum JobState {
    /// Waiting to download.
    Queued,
    /// Paused.
    Paused,
    /// Downloading.
    Downloading,
    /// Fetching the NZB from a URL.
    Grabbing,
    /// Fetching extra par2 files.
    Fetching,
    /// Checking.
    Checking,
    /// Waiting out the propagation delay.
    Propagating,
    /// Quick check of the files.
    QuickCheck,
    /// Verifying with par2.
    Verifying,
    /// Repairing with par2.
    Repairing,
    /// Unpacking.
    Extracting,
    /// Moving to the complete folder.
    Moving,
    /// Running the post-processing script.
    Running,
    /// Done.
    Completed,
    /// Failed.
    Failed,
    /// Deleted.
    Deleted,
}

impl From<JobStatus> for JobState {
    fn from(s: JobStatus) -> Self {
        match s {
            JobStatus::Queued => Self::Queued,
            JobStatus::Paused => Self::Paused,
            JobStatus::Downloading => Self::Downloading,
            JobStatus::Grabbing => Self::Grabbing,
            JobStatus::Fetching => Self::Fetching,
            JobStatus::Checking => Self::Checking,
            JobStatus::Propagating => Self::Propagating,
            JobStatus::QuickCheck => Self::QuickCheck,
            JobStatus::Verifying => Self::Verifying,
            JobStatus::Repairing => Self::Repairing,
            JobStatus::Extracting => Self::Extracting,
            JobStatus::Moving => Self::Moving,
            JobStatus::Running => Self::Running,
            JobStatus::Completed => Self::Completed,
            JobStatus::Failed => Self::Failed,
            JobStatus::Deleted => Self::Deleted,
        }
    }
}

/// `?offset=&limit=` paging. `limit` 0 or absent = everything.
#[derive(Debug, Clone, Copy, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct Paging {
    /// Rows to skip.
    #[serde(default)]
    pub offset: usize,
    /// Rows to return; 0 or absent = all.
    #[serde(default)]
    pub limit: usize,
}

impl Paging {
    /// The slice of `items` this page covers.
    pub(super) fn apply<T>(self, items: Vec<T>) -> Vec<T> {
        let it = items.into_iter().skip(self.offset);
        if self.limit == 0 {
            it.collect()
        } else {
            it.take(self.limit).collect()
        }
    }
}

/// Unix seconds to Unix milliseconds (`None` for 0 = unknown).
pub(super) fn ms(secs: i64) -> Option<i64> {
    (secs > 0).then(|| secs.saturating_mul(1000))
}
