//! Adapter for plain HTTP files.
//!
//! It probes the server for the file name, size and range support, and downloads with
//! the direct engine (resumable, segmented, speed-limited).

use super::{AdapterContext, PlatformInfo, SourceAdapter};
use crate::direct_download_engine::{self, DirectRequest};
use crate::download::{DownloadContext, DownloadOutcome, MediaDownloadRequest, SubtitleDownloadResult, SubtitleRequest};
use crate::error::{AppError, AppResult};
use crate::media_metadata::{MediaInfo, MediaKind, QualityOption};
use crate::security::filename::{extension_for_content_type, filename_from_url, sanitize_filename, split_extension};
use futures_util::future::BoxFuture;
use url::Url;

pub struct DirectFileAdapter;

impl SourceAdapter for DirectFileAdapter {
    fn id(&self) -> &'static str {
        "direct"
    }

    fn platform(&self, _url: &Url) -> PlatformInfo {
        PlatformInfo {
            id: "direct".into(),
            name: "Direct file".into(),
        }
    }

    fn fetch_metadata<'a>(&'a self, url: &'a Url, ctx: &'a AdapterContext) -> BoxFuture<'a, AppResult<MediaInfo>> {
        Box::pin(async move {
            let probe = direct_download_engine::probe(&ctx.http, url).await?;
            let raw_name = probe
                .filename
                .clone()
                .or_else(|| filename_from_url(&probe.final_url))
                .unwrap_or_else(|| "download".to_string());
            let mut file_name = sanitize_filename(&raw_name, "download");
            if split_extension(&file_name).1.is_empty() {
                if let Some(ext) = probe.content_type.as_deref().and_then(extension_for_content_type) {
                    file_name = format!("{file_name}.{ext}");
                }
            }
            let notes = if probe.accept_ranges {
                Vec::new()
            } else {
                vec!["The server does not support resuming this download.".to_string()]
            };
            Ok(MediaInfo {
                source_url: url.to_string(),
                platform_id: "direct".into(),
                platform: "Direct file".into(),
                kind: MediaKind::File,
                title: file_name.clone(),
                file_name: Some(file_name),
                file_size: probe.content_length,
                content_type: probe.content_type,
                webpage_url: Some(probe.final_url.to_string()),
                qualities: vec![QualityOption {
                    key: "original".into(),
                    label: "Original file".into(),
                    height: None,
                    available: true,
                    estimated_size: probe.content_length,
                    size_is_estimate: false,
                    hdr: false,
                    fps: None,
                }],
                notes,
                ..Default::default()
            })
        })
    }

    fn download<'a>(&'a self, request: MediaDownloadRequest, ctx: &'a DownloadContext) -> BoxFuture<'a, AppResult<DownloadOutcome>> {
        Box::pin(async move {
            direct_download_engine::download(
                &ctx.http,
                DirectRequest {
                    url: request.url,
                    dest_dir: request.dest_dir,
                    filename: request.manual_filename,
                    reserved_name: request.reserved_name,
                    connections: request.connections,
                    retries: request.retries,
                },
                ctx,
            )
            .await
        })
    }

    fn download_subtitles<'a>(
        &'a self,
        _request: SubtitleRequest,
        _ctx: &'a AdapterContext,
    ) -> BoxFuture<'a, AppResult<SubtitleDownloadResult>> {
        Box::pin(async { Err(AppError::not_supported("Subtitles are not available for direct file links.")) })
    }
}
