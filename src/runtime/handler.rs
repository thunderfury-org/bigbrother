use bigbrother_application::{
    import::recorded_import::RecordedImportService,
    import::{ImportRouteContext, MetadataLookup, ParsedMediaInfo},
    library::sync_strm::SyncTarget,
};
use bigbrother_domain::error::{self, AppResult};

use bigbrother_application::ops::import_summary::{
    NO_NEW_MEDIA_MESSAGE, format_import_summaries, format_verbose_import_notes,
    source_for_share_url,
};

use super::{context::CliContext, logger, telegram_export::TelegramExportIndexRuntimeRunner};

pub(crate) async fn run_import_share_url(
    data_dir: &str,
    url: &str,
    verbose: bool,
    description: Option<String>,
) -> AppResult<()> {
    if verbose {
        logger::init_console();
    }

    let ctx = CliContext::new(data_dir)?;
    let share_resolver = ctx.share_resolver();
    let import_service = ctx.import_service().await?;
    let identify_service = ctx.identify_service().await?;
    let metadata_lookup = MetadataLookup::default();
    let file_index_service = ctx.file_index_service().await?;
    let recorded = RecordedImportService::new(ctx.import_record_repository().await?);

    // Fetch raw files once
    let raw_files = resolve_share_url_raw_files(&share_resolver, url).await?;

    // Index: reuse raw files
    if !raw_files.is_empty()
        && let Err(err) = file_index_service
            .record_raw_files(raw_files.clone(), description.clone())
            .await
    {
        eprintln!("Warning: failed to index share url: {err}");
    }

    // Import: reuse raw files
    let descriptions: Vec<String> = description.into_iter().collect();
    let media_files = metadata_lookup.build_media_files(raw_files, descriptions);
    let source = source_for_share_url(url);
    let route = ImportRouteContext::from_import_source(&source);
    let imported = recorded
        .execute(source, move || async move {
            let outcome = identify_service.identify(media_files).await?;
            import_service
                .import_groups_with_route(outcome.groups, outcome.unmatched, route)
                .await
        })
        .await?;
    let summaries = format_import_summaries(&imported);
    let verbose_notes = if verbose {
        format_verbose_import_notes(&imported)
    } else {
        Vec::new()
    };

    if summaries.is_empty() {
        println!("{NO_NEW_MEDIA_MESSAGE}");
    } else {
        for summary in summaries {
            println!("{summary}");
        }
    }

    for note in verbose_notes {
        println!("{note}");
    }

    if verbose && imported.is_empty() {
        println!(
            "详细信息: 本次没有生成任何导入结果，常见原因包括分享中没有可识别媒体、TMDB 未匹配到条目，或电影资源在入库前就被判定为已存在且无需覆盖。"
        );
    }

    Ok(())
}

pub(crate) async fn run_share_parse(
    data_dir: &str,
    url: &str,
    description: Option<String>,
) -> AppResult<()> {
    let ctx = CliContext::new(data_dir)?;
    let share_resolver = ctx.share_resolver();
    let parse_service = ctx.parse_service().await?;

    let raw_files = resolve_share_url_raw_files(&share_resolver, url).await?;
    let descriptions: Vec<String> = description.into_iter().collect();
    let results = parse_service
        .parse_media_files(raw_files, descriptions)
        .await?;

    if results.is_empty() {
        println!("未找到可解析的媒体文件");
        return Ok(());
    }

    for line in format_parse_results(&results) {
        println!("{line}");
    }

    Ok(())
}

pub(crate) async fn run_share_list(data_dir: &str, url: &str) -> AppResult<()> {
    let ctx = CliContext::new(data_dir)?;
    let share_resolver = ctx.share_resolver();
    let raw_files = resolve_share_url_raw_files(&share_resolver, url).await?;

    for line in format_share_list_output(&raw_files) {
        println!("{line}");
    }

    Ok(())
}

pub(crate) async fn run_search_files(data_dir: &str, keyword: &str, limit: u64) -> AppResult<()> {
    let ctx = CliContext::new(data_dir)?;
    let service = ctx.file_index_service().await?;
    let results = service.search_files(keyword, limit).await?;
    if results.is_empty() {
        println!("未找到匹配文件");
        return Ok(());
    }

    for (index, record) in results.iter().enumerate() {
        let display_name = record
            .locations
            .first()
            .map(|location| location.file_name.as_str())
            .unwrap_or("(unknown)");
        println!("{}. {}", index + 1, display_name);
        println!("   size: {}", format_file_size(record.size));
        println!("   {}: {}", record.hash_type, record.hash_value);
        for location in &record.locations {
            println!("   file: {}", location.file_name);
            println!("   path: {}", location.file_path);
            for description in location.descriptions.iter().take(3) {
                println!("   description: {description}");
            }
        }
    }

    Ok(())
}

pub(crate) async fn run_telegram_export_index(
    data_dir: &str,
    input: &str,
    verbose: bool,
    delay_ms: u64,
    retry_all: bool,
) -> AppResult<()> {
    if verbose {
        logger::init_console();
    }

    let ctx = CliContext::new(data_dir)?;
    let (share_resolver, file_index_repo, state_repo) =
        ctx.telegram_export_index_services().await?;
    let runner = TelegramExportIndexRuntimeRunner::new(share_resolver, file_index_repo, state_repo);
    runner.run(input, delay_ms, retry_all).await
}

fn format_file_size(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = size as f64;
    let mut unit_index = 0;

    while value >= 1024.0 && unit_index < UNITS.len() - 1 {
        value /= 1024.0;
        unit_index += 1;
    }

    if unit_index == 0 {
        format!("{size} B")
    } else {
        format!("{value:.2} {} ({size} bytes)", UNITS[unit_index])
    }
}

fn format_share_list_output(raw_files: &[bigbrother_domain::share::RawFile]) -> Vec<String> {
    if raw_files.is_empty() {
        return vec!["未找到任何文件".to_owned()];
    }

    let mut lines = Vec::new();
    let mut total_size = 0_u64;

    for (index, file) in raw_files.iter().enumerate() {
        total_size += file.size;
        lines.push(format!("{}. {}", index + 1, file.name));
        lines.push(format!("   path: {}", display_share_path(&file.path)));
        lines.push(format!("   size: {}", format_file_size(file.size)));
        match &file.hash {
            bigbrother_domain::share::FileHash::Md5(value) => {
                lines.push(format!("   md5: {value}"))
            }
            bigbrother_domain::share::FileHash::Sha1(value) => {
                lines.push(format!("   sha1: {value}"))
            }
        }
        if index + 1 < raw_files.len() {
            lines.push(String::new());
        }
    }

    lines.push(String::new());
    lines.push(format!(
        "共 {} 个文件，总大小 {}",
        raw_files.len(),
        format_file_size(total_size)
    ));

    lines
}

fn format_parse_results(results: &[ParsedMediaInfo]) -> Vec<String> {
    let mut lines = Vec::new();

    for (index, info) in results.iter().enumerate() {
        match info {
            ParsedMediaInfo::Movie {
                file_name,
                path,
                titles,
                year,
                resolution,
                quality,
                video_codec,
                audio_codec,
                hdr,
                tmdb_id,
                tmdb_title,
                tmdb_year,
                subtitle_files,
            } => {
                lines.push(format!("{}. {}", index + 1, file_name));
                lines.push(format!("   路径: {}", display_share_path(path)));
                if !titles.is_empty() {
                    lines.push(format!("   标题: {}", titles.join(" / ")));
                }
                if !year.is_empty() {
                    lines.push(format!("   年份: {year}"));
                }
                let tech = format_tech_info(resolution, quality, video_codec, audio_codec, hdr);
                if !tech.is_empty() {
                    lines.push(format!("   {tech}"));
                }
                lines.push(format_tmdb(tmdb_id, tmdb_title, tmdb_year));
                if !subtitle_files.is_empty() {
                    lines.push(format!("   字幕: {}", subtitle_files.join(", ")));
                }
            }
            ParsedMediaInfo::Tv {
                file_name,
                path,
                titles,
                year,
                season_number,
                episode_number,
                second_episode_number,
                resolution,
                quality,
                video_codec,
                audio_codec,
                hdr,
                tmdb_id,
                tmdb_title,
                tmdb_year,
                subtitle_files,
            } => {
                lines.push(format!("{}. {}", index + 1, file_name));
                lines.push(format!("   路径: {}", display_share_path(path)));
                if !titles.is_empty() {
                    lines.push(format!("   标题: {}", titles.join(" / ")));
                }
                if !year.is_empty() {
                    lines.push(format!("   年份: {year}"));
                }
                if let Some(ep) =
                    format_episode(season_number, episode_number, second_episode_number)
                {
                    lines.push(format!("   集数: {ep}"));
                }
                let tech = format_tech_info(resolution, quality, video_codec, audio_codec, hdr);
                if !tech.is_empty() {
                    lines.push(format!("   {tech}"));
                }
                lines.push(format_tmdb(tmdb_id, tmdb_title, tmdb_year));
                if !subtitle_files.is_empty() {
                    lines.push(format!("   字幕: {}", subtitle_files.join(", ")));
                }
            }
            ParsedMediaInfo::Unmatched {
                file_name,
                path,
                titles,
                year,
            } => {
                lines.push(format!("{}. {}", index + 1, file_name));
                lines.push(format!("   路径: {}", display_share_path(path)));
                if !titles.is_empty() {
                    lines.push(format!("   标题: {}", titles.join(" / ")));
                }
                if !year.is_empty() {
                    lines.push(format!("   年份: {year}"));
                }
                lines.push("   TMDB: 未匹配".to_owned());
            }
        }

        if index + 1 < results.len() {
            lines.push(String::new());
        }
    }

    lines
}

fn format_tech_info(
    resolution: &str,
    quality: &str,
    video_codec: &str,
    audio_codec: &str,
    hdr: &str,
) -> String {
    let mut parts = Vec::new();
    if !resolution.is_empty() {
        parts.push(format!("分辨率: {resolution}"));
    }
    if !quality.is_empty() {
        parts.push(format!("质量: {quality}"));
    }
    if !video_codec.is_empty() {
        let codec = if !audio_codec.is_empty() {
            format!("{video_codec} / {audio_codec}")
        } else {
            video_codec.to_string()
        };
        parts.push(format!("编码: {codec}"));
    } else if !audio_codec.is_empty() {
        parts.push(format!("编码: {audio_codec}"));
    }
    if !hdr.is_empty() {
        parts.push(format!("HDR: {hdr}"));
    }
    parts.join(" | ")
}

fn format_episode(
    season: &Option<u32>,
    episode: &Option<u32>,
    second_episode: &Option<u32>,
) -> Option<String> {
    match (season, episode) {
        (Some(s), Some(e)) => {
            let ep = if let Some(e2) = second_episode {
                format!("S{s:02}E{e:02}-E{e2:02}")
            } else {
                format!("S{s:02}E{e:02}")
            };
            Some(ep)
        }
        (None, Some(e)) => Some(format!("E{e:02}")),
        _ => None,
    }
}

fn format_tmdb(id: &Option<u32>, title: &Option<String>, year: &Option<String>) -> String {
    match (id, title, year) {
        (Some(id), Some(title), Some(year)) => format!("   TMDB: {title} ({year}) [ID: {id}]"),
        (Some(id), Some(title), None) => format!("   TMDB: {title} [ID: {id}]"),
        _ => "   TMDB: 未匹配".to_owned(),
    }
}

fn display_share_path(path: &str) -> &str {
    if path.is_empty() { "/" } else { path }
}

async fn resolve_share_url_raw_files(
    resolver: &dyn bigbrother_application::ports::ShareResolver,
    url: &str,
) -> AppResult<Vec<bigbrother_domain::share::RawFile>> {
    resolver.raw_files_from_url(url).await?.ok_or_else(|| {
        error::AppError::InvalidParameter(format!(
            "unsupported share url '{url}', expected pan123, pan115, or quark share link"
        ))
    })
}

pub(crate) async fn run_auth_pan123(
    data_dir: &str,
    drive_id: Option<&str>,
    force: bool,
) -> AppResult<()> {
    logger::init_console();

    let ctx = CliContext::new(data_dir)?;
    run_auth_pan123_with_ctx(&ctx, drive_id, force).await
}

fn resolve_pan123_drive<'a>(
    drives: &'a [bigbrother_config::config::DriveConfig],
    drive_id: Option<&str>,
) -> AppResult<(&'a str, &'a bigbrother_config::config::Pan123DriveConfig)> {
    if let Some(id) = drive_id.map(str::trim).filter(|s| !s.is_empty()) {
        let drive = drives
            .iter()
            .find(|d| d.id == id)
            .ok_or_else(|| error::AppError::NotFound(format!("未找到网盘配置: {id}")))?;
        let cfg = drive.pan123().ok_or_else(|| {
            error::AppError::InvalidParameter(format!(
                "网盘 '{id}' 类型为 {}，不是 pan123 网盘",
                drive.provider
            ))
        })?;
        return Ok((drive.id.as_str(), cfg));
    }

    let pan123_drives: Vec<(&str, &bigbrother_config::config::Pan123DriveConfig)> = drives
        .iter()
        .filter_map(|d| d.pan123().map(|cfg| (d.id.as_str(), cfg)))
        .collect();
    match pan123_drives.as_slice() {
        [] => Err(error::AppError::InvalidParameter(
            "未配置任何 pan123 网盘".to_owned(),
        )),
        [(id, cfg)] => Ok((*id, *cfg)),
        _ => Err(error::AppError::InvalidParameter(
            "存在多个 pan123 网盘，请使用 --drive <drive_id> 指定目标网盘".to_owned(),
        )),
    }
}

async fn run_auth_pan123_with_ctx(
    ctx: &CliContext,
    drive_id: Option<&str>,
    force: bool,
) -> AppResult<()> {
    let (resolved_id, pan123_config) = resolve_pan123_drive(ctx.config().get_drives(), drive_id)?;
    let drive_auth = ctx.drive_auth_service();

    println!("==================================================");
    println!("🔍 123 云盘（pan123）授权测试");
    println!("==================================================");
    println!("配置信息：");
    println!("  - 网盘 ID: {}", resolved_id);
    let username = pan123_config.username.trim();
    let masked_user = if username.chars().count() > 7 {
        let chars: Vec<char> = username.chars().collect();
        let prefix: String = chars[..3].iter().collect();
        let suffix: String = chars[chars.len() - 4..].iter().collect();
        format!("{prefix}****{suffix}")
    } else if !username.is_empty() {
        "***".to_string()
    } else {
        "(未配置)".to_string()
    };
    println!("  - 用户名/手机号: {}", masked_user);
    println!("  - 鉴权服务地址: {}", pan123_config.auth_server_base_url);
    println!("  - 强制重新授权: {}", if force { "是" } else { "否" });
    println!("--------------------------------------------------");

    if force {
        println!("正在清除本地 Token 缓存并重新发起授权...");
    }

    println!("正在获取 / 验证 Access Token & OpenAPI 接口 (根目录列表)...");
    let outcome = if force {
        drive_auth.force_reauthorize(resolved_id).await
    } else {
        drive_auth.test_connection(resolved_id).await
    }
    .map_err(|failure| failure.error)?;

    println!(
        "✅ Access Token 获取成功: {}",
        outcome
            .verify
            .masked_access_token
            .as_deref()
            .unwrap_or("***")
    );
    println!(
        "✅ OpenAPI 调用成功！根目录下文件/目录数量: {}",
        outcome.verify.root_entry_count
    );
    println!("==================================================");
    println!("🎉 123 云盘授权验证通过！");
    println!("==================================================");

    Ok(())
}

pub(crate) async fn run_auth_pan115(
    data_dir: &str,
    drive_id: Option<&str>,
    openapi_only: bool,
) -> AppResult<()> {
    logger::init_console();

    let ctx = CliContext::new(data_dir)?;
    run_auth_pan115_with_ctx(
        &ctx,
        drive_id,
        openapi_only,
        std::time::Duration::from_secs(2),
    )
    .await
}

fn resolve_pan115_drive<'a>(
    drives: &'a [bigbrother_config::config::DriveConfig],
    drive_id: Option<&str>,
) -> AppResult<(&'a str, &'a bigbrother_config::config::Pan115DriveConfig)> {
    if let Some(id) = drive_id.map(str::trim).filter(|s| !s.is_empty()) {
        let drive = drives
            .iter()
            .find(|d| d.id == id)
            .ok_or_else(|| error::AppError::NotFound(format!("未找到网盘配置: {id}")))?;
        let cfg = drive.pan115().ok_or_else(|| {
            error::AppError::InvalidParameter(format!(
                "网盘 '{id}' 类型为 {}，不是 pan115 网盘",
                drive.provider
            ))
        })?;
        return Ok((drive.id.as_str(), cfg));
    }

    let pan115_drives: Vec<(&str, &bigbrother_config::config::Pan115DriveConfig)> = drives
        .iter()
        .filter_map(|d| d.pan115().map(|cfg| (d.id.as_str(), cfg)))
        .collect();
    match pan115_drives.as_slice() {
        [] => Err(error::AppError::InvalidParameter(
            "未配置任何 pan115 网盘".to_owned(),
        )),
        [(id, cfg)] => Ok((*id, *cfg)),
        _ => Err(error::AppError::InvalidParameter(
            "存在多个 pan115 网盘，请使用 --drive <drive_id> 指定目标网盘".to_owned(),
        )),
    }
}

pub(crate) fn render_terminal_qr(content: &str) -> AppResult<String> {
    let code = qrcode::QrCode::new(content.as_bytes())
        .map_err(|e| error::AppError::Internal(format!("生成 115 授权二维码失败: {e}")))?;
    Ok(code
        .render::<qrcode::render::unicode::Dense1x2>()
        .dark_color(qrcode::render::unicode::Dense1x2::Light)
        .light_color(qrcode::render::unicode::Dense1x2::Dark)
        .quiet_zone(true)
        .build())
}

pub async fn run_auth_pan115_with_endpoints(
    data_dir: &str,
    drive_id: Option<&str>,
    openapi_only: bool,
    poll_interval: std::time::Duration,
    endpoints: super::context::EndpointOverrides,
) -> AppResult<()> {
    let ctx = CliContext::new_with_endpoints(data_dir, endpoints)?;
    run_auth_pan115_with_ctx(&ctx, drive_id, openapi_only, poll_interval).await
}

pub(crate) async fn run_auth_pan115_with_ctx(
    ctx: &CliContext,
    drive_id: Option<&str>,
    openapi_only: bool,
    poll_interval: std::time::Duration,
) -> AppResult<()> {
    use bigbrother_application::ports::{DriveQrAuthMode, DriveQrPollOutcome};

    let (resolved_id, pan115_config) = resolve_pan115_drive(ctx.config().get_drives(), drive_id)?;
    let drive_auth = ctx.drive_auth_service();

    let effective_client_id = {
        let trimmed = pan115_config.client_id.trim();
        if trimmed.is_empty() {
            bigbrother_clients::pan115_drive::DEFAULT_PAN115_CLIENT_ID
        } else {
            trimmed
        }
    };

    println!("==================================================");
    println!("🔍 115 网盘（pan115）扫码授权");
    println!("==================================================");
    println!("配置信息：");
    println!("  - 网盘 ID: {resolved_id}");
    println!("  - Client ID: {effective_client_id}");
    println!(
        "  - 授权模式: {}",
        if openapi_only {
            "仅 OpenAPI（不保存 Cookie）"
        } else {
            "混合单次扫码（同时获取 Cookie 与 OpenAPI）"
        }
    );
    println!("--------------------------------------------------");

    let start = drive_auth.start_qr_auth(resolved_id, openapi_only).await?;
    println!(
        "请使用 115 App 扫描下方二维码（有效期 {} 秒）：",
        start.expires_in
    );
    println!();
    println!("{}", render_terminal_qr(&start.qrcode_url)?);
    println!("二维码链接: {}", start.qrcode_url);

    let mut notified_scanned = false;
    loop {
        if !poll_interval.is_zero() {
            tokio::time::sleep(poll_interval).await;
        }
        let poll = drive_auth
            .poll_qr_auth(resolved_id, &start.session_id)
            .await?;
        match poll.outcome {
            DriveQrPollOutcome::Waiting => {}
            DriveQrPollOutcome::Scanned => {
                if !notified_scanned {
                    println!("📱 已扫码，请在 115 App 中点击确认授权...");
                    notified_scanned = true;
                }
            }
            DriveQrPollOutcome::FallbackPkce {
                qrcode_url, error, ..
            } => {
                notified_scanned = false;
                println!("⚠️ 自动获取 OpenAPI Token 失败（已保存 Cookie）: {error}");
                println!("请使用 115 App 再次扫描下方 PKCE 二维码完成 OpenAPI 授权：");
                println!();
                println!("{}", render_terminal_qr(&qrcode_url)?);
                println!("PKCE 二维码链接: {qrcode_url}");
            }
            DriveQrPollOutcome::Confirmed { mode, has_cookie } => {
                let mode_label = match mode {
                    DriveQrAuthMode::Hybrid => "混合授权",
                    DriveQrAuthMode::OpenApiOnly => "OpenAPI 授权",
                };
                println!(
                    "✅ 115 扫码确认成功（{mode_label}，Cookie 状态: {}）",
                    if has_cookie { "已就绪" } else { "未保存" }
                );
                break;
            }
            DriveQrPollOutcome::Expired => {
                return Err(error::AppError::Unauthorized(
                    "115 授权二维码已过期，请重新执行扫码命令".to_owned(),
                ));
            }
            DriveQrPollOutcome::Canceled => {
                return Err(error::AppError::Unauthorized(
                    "已在 115 App 中取消本次扫码授权".to_owned(),
                ));
            }
        }
    }

    println!("正在验证 OpenAPI 接口连接 (用户信息 & 根目录列表)...");
    let outcome = drive_auth
        .test_connection(resolved_id)
        .await
        .map_err(|failure| failure.error)?;
    println!(
        "✅ Access Token 获取成功: {}",
        outcome
            .verify
            .masked_access_token
            .as_deref()
            .unwrap_or("***")
    );
    println!(
        "✅ OpenAPI 调用成功！根目录下文件/目录数量: {}",
        outcome.verify.root_entry_count
    );
    println!("==================================================");
    println!("🎉 115 网盘授权验证通过！");
    println!("==================================================");

    Ok(())
}

pub(crate) async fn run_auth_quark(data_dir: &str, drive_id: Option<&str>) -> AppResult<()> {
    logger::init_console();

    let ctx = CliContext::new(data_dir)?;
    run_auth_quark_with_ctx(&ctx, drive_id, std::time::Duration::from_secs(2)).await
}

fn resolve_quark_drive<'a>(
    drives: &'a [bigbrother_config::config::DriveConfig],
    drive_id: Option<&str>,
) -> AppResult<(&'a str, &'a bigbrother_config::config::QuarkDriveConfig)> {
    if let Some(id) = drive_id.map(str::trim).filter(|s| !s.is_empty()) {
        let drive = drives
            .iter()
            .find(|d| d.id == id)
            .ok_or_else(|| error::AppError::NotFound(format!("未找到网盘配置: {id}")))?;
        let cfg = drive.quark().ok_or_else(|| {
            error::AppError::InvalidParameter(format!("网盘 '{id}' 不是 quark 提供方"))
        })?;
        return Ok((drive.id.as_str(), cfg));
    }

    let quark_drives: Vec<(&str, &bigbrother_config::config::QuarkDriveConfig)> = drives
        .iter()
        .filter_map(|d| d.quark().map(|cfg| (d.id.as_str(), cfg)))
        .collect();
    match quark_drives.as_slice() {
        [] => Err(error::AppError::InvalidParameter(
            "config.yaml 中未配置任何 quark 网盘，请先在 drives 中添加夸克网盘".to_owned(),
        )),
        [(id, cfg)] => Ok((*id, *cfg)),
        _ => {
            let ids = quark_drives
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>()
                .join(", ");
            Err(error::AppError::InvalidParameter(format!(
                "存在多个 quark 网盘 ({ids})，请使用 --drive <id> 指定目标网盘"
            )))
        }
    }
}

pub async fn run_auth_quark_with_endpoints(
    data_dir: &str,
    drive_id: Option<&str>,
    poll_interval: std::time::Duration,
    endpoints: super::context::EndpointOverrides,
) -> AppResult<()> {
    let ctx = CliContext::new_with_endpoints(data_dir, endpoints)?;
    run_auth_quark_with_ctx(&ctx, drive_id, poll_interval).await
}

pub(crate) async fn run_auth_quark_with_ctx(
    ctx: &CliContext,
    drive_id: Option<&str>,
    poll_interval: std::time::Duration,
) -> AppResult<()> {
    use base64::Engine;
    use bigbrother_application::ports::DriveQrPollOutcome;

    let (resolved_id, quark_config) = resolve_quark_drive(ctx.config().get_drives(), drive_id)?;
    let drive_auth = ctx.drive_auth_service();

    println!("==================================================");
    println!("🔍 夸克网盘（quark）TV 扫码授权");
    println!("==================================================");
    println!("配置信息：");
    println!("  - 网盘 ID: {resolved_id}");
    println!("  - TV 令牌服务: {}", quark_config.tv_auth_server_base_url);
    println!(
        "  - 网页 Cookie: {}",
        if quark_config.cookie.trim().is_empty() {
            "未配置（仅同步与 302 播放，无法转存）"
        } else {
            "已配置"
        }
    );
    println!("--------------------------------------------------");

    let start = drive_auth.start_qr_auth(resolved_id, true).await?;
    if let Some(image_data_url) = start.qrcode_image.as_deref()
        && let Some(b64) = image_data_url.split_once(',').map(|(_, b)| b)
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.trim())
    {
        let qr_dir = std::path::Path::new(&ctx.config().get_cache_dir())
            .join("drives")
            .join(resolved_id);
        let _ = std::fs::create_dir_all(&qr_dir);
        let qr_path = qr_dir.join("quark_qr.jpg");
        if std::fs::write(&qr_path, &bytes).is_ok() {
            println!("二维码图片已保存到: {}", qr_path.display());
        }
    }
    println!(
        "请使用夸克 App 扫描二维码完成 TV 授权（也可在 Web 控制台扫码，有效期 {} 秒）...",
        start.expires_in
    );

    loop {
        if !poll_interval.is_zero() {
            tokio::time::sleep(poll_interval).await;
        }
        let poll = drive_auth
            .poll_qr_auth(resolved_id, &start.session_id)
            .await?;
        match poll.outcome {
            DriveQrPollOutcome::Waiting | DriveQrPollOutcome::Scanned => {}
            DriveQrPollOutcome::Confirmed { has_cookie, .. } => {
                println!(
                    "✅ 夸克 TV 扫码确认成功（网页 Cookie 状态: {}）",
                    if has_cookie { "已就绪" } else { "未配置" }
                );
                break;
            }
            DriveQrPollOutcome::Expired => {
                return Err(error::AppError::Unauthorized(
                    "夸克授权二维码已过期，请重新执行扫码命令".to_owned(),
                ));
            }
            DriveQrPollOutcome::Canceled | DriveQrPollOutcome::FallbackPkce { .. } => {
                return Err(error::AppError::Unauthorized(
                    "本次夸克扫码授权未完成".to_owned(),
                ));
            }
        }
    }

    println!("正在验证夸克通道连接 (TV 用户信息 & 根目录列表)...");
    let outcome = drive_auth
        .test_connection(resolved_id)
        .await
        .map_err(|failure| failure.error)?;
    println!(
        "✅ TV Access Token 获取成功: {}",
        outcome
            .verify
            .masked_access_token
            .as_deref()
            .unwrap_or("***")
    );
    println!(
        "✅ 接口调用成功！根目录下文件/目录数量: {}",
        outcome.verify.root_entry_count
    );
    println!("==================================================");
    println!("🎉 夸克网盘授权验证通过！");
    println!("==================================================");

    Ok(())
}

pub(crate) async fn run_sync(data_dir: &str, drive_id: Option<&str>) -> AppResult<()> {
    logger::init_console();

    let ctx = CliContext::new(data_dir)?;
    let repo = ctx.media_library_repo().await?;
    let service = ctx.business_runtime().snapshot_sync_strm_service(repo);
    let target = drive_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|id| SyncTarget::Drive(id.to_owned()))
        .unwrap_or(SyncTarget::AllEnabled);

    let report = service.execute_target(target).await?;
    println!(
        "同步完成: created={} modified={} deleted={} unchanged={} skipped_unmatched={} conflicts={}",
        report.created,
        report.modified,
        report.deleted,
        report.unchanged,
        report.skipped_unmatched,
        report.conflict_count
    );
    for drive in &report.drives {
        if let Some(err) = &drive.error {
            println!(
                "  - [{}] {} (priority={}): {} - {}",
                drive.drive_id,
                drive.drive_name,
                drive.priority,
                drive.status.as_str(),
                err
            );
        } else {
            println!(
                "  - [{}] {} (priority={}): {} (scanned={} upserted={} pruned={})",
                drive.drive_id,
                drive.drive_name,
                drive.priority,
                drive.status.as_str(),
                drive.scanned_files,
                drive.upserted_files,
                drive.pruned_files
            );
        }
    }
    for conflict in &report.conflicts {
        println!(
            "  ! conflict {:?} tmdb={} winner=[{}] {} ({} bytes)",
            conflict.media_type,
            conflict.tmdb_id,
            conflict.winner_drive_id,
            conflict.winner_logical_rel_path,
            conflict.winner_size
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{format_file_size, format_share_list_output, resolve_share_url_raw_files};
    use bigbrother_application::ports::ShareResolver;
    use bigbrother_domain::{
        error::AppResult,
        share::{FileHash, RawFile},
    };

    #[derive(Clone)]
    struct FakeShareResolver {
        result: Option<Vec<RawFile>>,
    }

    #[async_trait::async_trait]
    impl ShareResolver for FakeShareResolver {
        async fn raw_files_from_url(&self, _url: &str) -> AppResult<Option<Vec<RawFile>>> {
            Ok(self.result.clone())
        }
    }

    #[tokio::test]
    async fn resolve_share_url_raw_files_rejects_unsupported_provider() {
        let err = resolve_share_url_raw_files(
            &FakeShareResolver { result: None },
            "https://example.com/s/test",
        )
        .await
        .unwrap_err();

        assert!(matches!(
            err,
            bigbrother_domain::error::AppError::InvalidParameter(_)
        ));
        assert!(err.to_string().contains("unsupported share url"));
    }

    #[tokio::test]
    async fn resolve_share_url_raw_files_rejects_pan189_url() {
        use bigbrother_clients::{pan115, pan123, quark};
        use bigbrother_infra::share::{
            pan115::Pan115ShareService, pan123::Pan123ShareService, quark::QuarkShareService,
            resolver::ShareResolverService,
        };

        let resolver = ShareResolverService::new(
            Pan123ShareService::new(pan123::Client::new(
                "",
                "",
                "https://api.oplist.org",
                "/tmp/unused",
            )),
            Pan115ShareService::new(pan115::Client::new()),
            QuarkShareService::new(quark::QuarkShareClient::default()),
        );

        for url in [
            "https://cloud.189.cn/t/share189",
            "https://cloud.189.cn/web/share?code=share189",
        ] {
            let err = resolve_share_url_raw_files(&resolver, url)
                .await
                .unwrap_err();
            assert!(matches!(
                err,
                bigbrother_domain::error::AppError::InvalidParameter(_)
            ));
            let message = err.to_string();
            assert!(message.contains("pan123, pan115, or quark"), "{message}");
            assert!(!message.contains("pan189"), "{message}");
        }
    }

    #[test]
    fn format_file_size_keeps_bytes_and_adds_readable_unit() {
        assert_eq!(
            format_file_size(6_517_230_688),
            "6.07 GiB (6517230688 bytes)"
        );
        assert_eq!(format_file_size(512), "512 B");
    }

    #[test]
    fn format_share_list_output_uses_expected_text_layout() {
        let output = format_share_list_output(&[
            RawFile {
                id: Some("1".into()),
                source_file_token: None,
                name: "Movie.mkv".into(),
                hash: FileHash::Md5("abcdef0123456789abcdef0123456789".into()),
                size: 6_517_230_688,
                path: String::new(),
            },
            RawFile {
                id: None,
                source_file_token: None,
                name: "Episode 01.mkv".into(),
                hash: FileHash::Sha1("abcdef0123456789abcdef0123456789abcdef01".into()),
                size: 512,
                path: "/Show/Season 01".into(),
            },
        ]);

        assert_eq!(
            output,
            vec![
                "1. Movie.mkv",
                "   path: /",
                "   size: 6.07 GiB (6517230688 bytes)",
                "   md5: abcdef0123456789abcdef0123456789",
                "",
                "2. Episode 01.mkv",
                "   path: /Show/Season 01",
                "   size: 512 B",
                "   sha1: abcdef0123456789abcdef0123456789abcdef01",
                "",
                "共 2 个文件，总大小 6.07 GiB (6517231200 bytes)",
            ]
        );
    }

    #[test]
    fn format_share_list_output_reports_empty_result() {
        assert_eq!(format_share_list_output(&[]), vec!["未找到任何文件"]);
    }

    #[tokio::test]
    async fn run_auth_pan123_with_ctx_supports_cached_test_and_force_reauthorize() {
        use crate::runtime::context::{CliContext, EndpointOverrides};
        use base64::{Engine, engine::general_purpose};
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{method, path},
        };

        let server = MockServer::start().await;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data_dir =
            std::env::temp_dir().join(format!("bb-cli-auth-test-{}-{nanos}", std::process::id()));
        fs::create_dir_all(data_dir.join("config")).unwrap();
        fs::write(
            data_dir.join("config/config.yaml"),
            format!(
                r#"
drives:
  - id: pan123-main
    name: 主 123 网盘
    provider: pan123
    enabled: true
    priority: 100
    remote_path: /Media
    username: "13800138000"
    password: "cli-secret-password"
    auth_server_base_url: {}
"#,
                server.uri()
            ),
        )
        .unwrap();

        let auth_url = format!(
            "{}/auth?client_id=cid&redirect_uri={}/callback&scope=user:base&state=OpenList",
            server.uri(),
            server.uri()
        );
        Mock::given(method("GET"))
            .and(path("/123cloud/requests"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "text": auth_url
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/user/sign_in"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "token": "web-tok" }
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/oauth2/user/authorize"))
            .respond_with(ResponseTemplate::new(302).insert_header(
                "Location",
                format!("{}/callback?code=c1&state=OpenList", server.uri()),
            ))
            .expect(1)
            .mount(&server)
            .await;
        let fragment = general_purpose::STANDARD.encode(
            serde_json::json!({
                "access_token": "forced-access-token",
                "refresh_token": "forced-refresh-token",
            })
            .to_string(),
        );
        Mock::given(method("GET"))
            .and(path("/callback"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", format!("{}/#{}", server.uri(), fragment)),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/file/list"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": [] }
            })))
            .expect(2)
            .mount(&server)
            .await;

        let ctx = CliContext::new_with_endpoints(
            data_dir.to_str().unwrap(),
            EndpointOverrides {
                pan123_base_url: Some(server.uri()),
                ..Default::default()
            },
        )
        .unwrap();
        let cache_file = data_dir.join("cache/drives/pan123-main/open_api_token.json");
        fs::create_dir_all(cache_file.parent().unwrap()).unwrap();
        fs::write(
            &cache_file,
            serde_json::json!({
                "token": "cached-access-token",
                "refresh_token": "cached-rt",
                "expire": "2099-01-01T00:00:00Z"
            })
            .to_string(),
        )
        .unwrap();

        // First call without --force reuses cached token
        super::run_auth_pan123_with_ctx(&ctx, None, false)
            .await
            .unwrap();
        // Second call with --force clears cache and triggers OAuth flow
        super::run_auth_pan123_with_ctx(&ctx, Some("pan123-main"), true)
            .await
            .unwrap();

        let disk_raw = fs::read_to_string(&cache_file).unwrap();
        assert!(disk_raw.contains("forced-access-token"));
        let _ = fs::remove_dir_all(data_dir);
    }
}
