//! End-to-end: addfile → two servers with missing articles → par2 repair → unpack (RAR, 7z,
//! zip) → TV sorting → user script → history.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use fenzbd_testkit::{Packing, skip_unrar_tests};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pipeline_rar() {
    if skip_unrar_tests() {
        assert!(
            std::env::var_os("CI").is_none(),
            "FENZBD_SKIP_UNRAR_TESTS must not be set in CI: the RAR pipeline has to run there"
        );
        #[allow(clippy::print_stdout)]
        {
            println!("SKIPPED pipeline_rar: FENZBD_SKIP_UNRAR_TESTS is set (needs unrar)");
        }
        return;
    }
    common::full_pipeline(
        Packing::Rar {
            volume_size: Some(1_000_000),
        },
        1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pipeline_7z() {
    common::full_pipeline(Packing::SevenZip, 2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pipeline_zip() {
    common::full_pipeline(Packing::Zip, 3).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pipeline_plain_files() {
    common::full_pipeline(Packing::None, 4).await;
}
