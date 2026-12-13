use crate::*;
use crate::{
    assets::AssetStore,
    db::{Database, Table},
};
use yoto_domain::*;
#[test]
fn encrypted_assets_detect_tamper_and_truncation() {
    let root = tempfile::tempdir().unwrap();
    let store = AssetStore::new(root.path().to_owned(), [3; 32]).unwrap();
    let file = root.path().join("plain.mp3");
    let bytes = vec![77; 150_000];
    std::fs::write(&file, &bytes).unwrap();
    let asset = store.put(&file, "mp3").unwrap();
    let lease = store.materialize(&asset).unwrap();
    assert_eq!(std::fs::read(lease.path()).unwrap(), bytes);
    let path = root.path().join("assets").join(format!("{}.yma", asset.id));
    let mut encrypted = std::fs::read(&path).unwrap();
    assert!(!encrypted.windows(64).any(|v| v == &bytes[..64]));
    encrypted[100] ^= 1;
    std::fs::write(&path, &encrypted).unwrap();
    assert!(store.materialize(&asset).is_err());
    encrypted.truncate(45);
    std::fs::write(&path, &encrypted).unwrap();
    assert!(store.materialize(&asset).is_err());
}
#[test]
fn sqlcipher_revision_cas_survives_restart() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("db");
    let db = Database::open(&path, &[4; 32]).unwrap();
    let mut p = Playlist::new("Before".into()).unwrap();
    db.save_playlist(&p).unwrap();
    let base = p.revision;
    p.title = "After".into();
    p.touch().unwrap();
    db.save_playlist_cas(&p, base).unwrap();
    let mut stale = p.clone();
    stale.title = "Stale".into();
    assert!(matches!(
        db.save_playlist_cas(&stale, base),
        Err(Failure::Conflict)
    ));
    drop(db);
    assert!(
        !std::fs::read(&path)
            .unwrap()
            .starts_with(b"SQLite format 3")
    );
    assert!(Database::open(&path, &[5; 32]).is_err());
    let db = Database::open(&path, &[4; 32]).unwrap();
    assert_eq!(
        db.get::<Playlist>(Table::Playlist, &p.id.to_string())
            .unwrap()
            .unwrap()
            .title,
        "After"
    );
}
fn tools() -> crate::media::Tools {
    crate::media::Tools::at(
        std::env::var_os("YOTO_TEST_TOOLS")
            .expect("Set YOTO_TEST_TOOLS to verified bundled tools")
            .into(),
    )
}
#[tokio::test]
async fn real_import_trim_and_selected_recipe() {
    crate::diagnostics::smoke(tools()).await.unwrap();
}
#[test]
fn opus_preview_uses_exact_transient_pcm_and_validates_cancel_and_duration() {
    use std::sync::{Arc, atomic::AtomicBool};
    let root = tempfile::tempdir().unwrap();
    let tools = tools();
    let input = root.path().join("fixture.opus");
    let mut generate = crate::media::command(&tools.ffmpeg);
    generate
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=6",
            "-ac",
            "2",
            "-c:a",
            "opus",
            "-strict",
            "-2",
            "-y",
        ])
        .arg(&input);
    assert!(
        crate::process::output(generate, 100_000, std::time::Duration::from_secs(30))
            .unwrap()
            .status
            .success()
    );
    let source = tools.probe(&input).unwrap();
    assert_eq!(source.codec, "opus");
    let store = AssetStore::new(root.path().join("catalogue"), [79; 32]).unwrap();
    let lease = store.lease("wav").unwrap();
    let path = lease.path().to_owned();
    let trim = TrimRange::new(
        MediaTime::from_seconds(1.).unwrap(),
        MediaTime::from_seconds(4.).unwrap(),
        source.duration,
    )
    .unwrap();
    let decoded = tools.preview(&input, lease.path(), trim).unwrap();
    assert_eq!(decoded.codec, "pcm_s16le");
    assert_eq!(decoded.duration, MediaTime::from_seconds(3.).unwrap());
    let decoder = rodio::Decoder::try_from(std::fs::File::open(lease.path()).unwrap()).unwrap();
    assert_eq!(decoder.count(), 3 * Rules::SAMPLE_RATE as usize * 2);
    let too_long: TrimRange =
        serde_json::from_value(serde_json::json!([1_000_000, 9_000_000])).unwrap();
    assert!(matches!(
        tools.preview(&input, lease.path(), too_long),
        Err(Failure::Validation(_))
    ));
    let _guard = crate::process::OperationGuard::install(Arc::new(AtomicBool::new(true)));
    assert!(matches!(
        tools.preview(&input, lease.path(), trim),
        Err(Failure::Cancelled)
    ));
    drop(lease);
    assert!(!path.exists());
}
#[test]
fn whole_webm_opus_preview_accepts_the_shorter_decoded_tail() {
    // WebM announces a millisecond-rounded duration that counts Opus pre-skip and padding,
    // so the decoded audio ends a few milliseconds early.
    let root = tempfile::tempdir().unwrap();
    let tools = tools();
    let input = root.path().join("fixture.webm");
    let mut generate = crate::media::command(&tools.ffmpeg);
    generate
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=6.01",
            "-ac",
            "2",
            "-ar",
            "48000",
            // The bundled ffmpeg has only its own Opus encoder, which is marked experimental.
            "-c:a",
            "opus",
            "-strict",
            "experimental",
            "-y",
        ])
        .arg(&input);
    assert!(
        crate::process::output(generate, 100_000, std::time::Duration::from_secs(30))
            .unwrap()
            .status
            .success()
    );
    let source = tools.probe(&input).unwrap();
    let whole = TrimRange::new(MediaTime::ZERO, source.duration, source.duration).unwrap();
    let store = AssetStore::new(root.path().join("catalogue"), [80; 32]).unwrap();
    let lease = store.lease("wav").unwrap();
    let decoded = tools.preview(&input, lease.path(), whole).unwrap();
    assert!(decoded.duration <= source.duration);
    assert!(source.duration.seconds() - decoded.duration.seconds() < 0.1);
    // A playhead dropped near the end decodes a range running to the source's end, which
    // may also end early.
    let near_end = MediaTime::from_seconds(source.duration.seconds() - 0.1).unwrap();
    let last = tools
        .preview(&input, lease.path(), whole.played_from(near_end))
        .unwrap();
    assert!(last.duration.seconds() > 0.9 && last.duration.seconds() <= 1.);
}
#[tokio::test]
async fn device_contract_requires_online_and_preserves_unmanaged_settings() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("GET")).and(path("/device-v2/devices/mine"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"devices":[{"deviceId":"player","name":"Player","online":false,"deviceType":"v2","futureCapability":42}]})))
        .mount(&server).await;
    let devices = api.devices("token").await.unwrap();
    assert!(!devices[0].online);
    assert_eq!(devices[0].extra["futureCapability"], 42);
    Mock::given(method("GET")).and(path("/device-v2/player/config"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"device":{"deviceId":"player","config":{"repeatAll":true,"alarms":[{"futureAlarm":"preserve"}],"clockFace":"digital-sun","futureSetting":42}}})))
        .mount(&server).await;
    let device = DeviceId::new("player").unwrap();
    let mut config = api
        .device_config("token", &device)
        .await
        .unwrap()
        .device
        .config;
    config.repeat_all = Some(false);
    Mock::given(method("PUT")).and(path("/device-v2/player/config"))
        .and(body_json(serde_json::json!({"name":"Renamed","config":{"repeatAll":false,"alarms":[{"futureAlarm":"preserve"}],"clockFace":"digital-sun","futureSetting":42}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"}))).expect(1).mount(&server).await;
    api.update_device(
        "token",
        &device,
        yoto_api_generated::models::DeviceConfigWrite::new(config, "Renamed".into()),
    )
    .await
    .unwrap();
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/device-v2/devices/mine"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"devices":[{"deviceId":"player","name":"Player"}]}),
            ),
        )
        .mount(&server)
        .await;
    assert!(matches!(
        api.devices("token").await,
        Err(Failure::Compatibility(_))
    ));
}
#[tokio::test]
async fn group_card_items_and_binary_family_image_follow_generated_contract() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("POST"))
        .and(path("/card/family/library/groups"))
        .and(body_json(
            serde_json::json!({"name":"Group","items":[{"contentId":"card-one"}]}),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"id":"group-one"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    api.save_group(
        "token",
        None,
        "Group",
        &[CardId::new("card-one").unwrap()],
        None,
    )
    .await
    .unwrap();
    Mock::given(method("GET")).and(path("/card/family/library/groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"id":"group-one","name":"Group","items":[{"contentId":"card-one"}]}]))).mount(&server).await;
    assert_eq!(
        api.groups("token").await.unwrap()[0].cards[0].as_str(),
        "card-one"
    );
    let temp = tempfile::tempdir().unwrap();
    let png = temp.path().join("image.png");
    image::RgbaImage::new(16, 16).save(&png).unwrap();
    Mock::given(method("POST")).and(path("/media/family/images"))
        .and(header("content-type","application/octet-stream")).and(body_bytes(std::fs::read(&png).unwrap()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"imageId":"image-one","url":"https://api.yotoplay.com/media/family/images/image-one"}))).expect(1).mount(&server).await;
    assert_eq!(
        api.upload_family_image("token", &png)
            .await
            .unwrap()
            .as_str(),
        "image-one"
    );
    Mock::given(method("GET"))
        .and(path("/media/family/images/image-one"))
        .and(query_param("width", "320"))
        .and(query_param("height", "320"))
        .and(header("authorization", "Bearer token"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "location",
            "https://media.example/image?signature=short-lived",
        ))
        .expect(1)
        .mount(&server)
        .await;
    let location = yoto_api_generated::apis::family_api::get_a_family_image(
        &api.configuration("token"),
        "image-one",
        320,
        320,
    )
    .await
    .unwrap();
    assert_eq!(
        location,
        "https://media.example/image?signature=short-lived"
    );
}
#[tokio::test]
async fn competing_ui_mcp_sessions_share_one_owner() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let (a, b) = tokio::join!(
        Session::connect(profile.clone(), tools(), true),
        Session::connect(profile, tools(), true)
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ne!(a.is_owner(), b.is_owner());
    a.execute(Command::NewPlaylist("UI".into())).await.unwrap();
    b.execute(Command::NewPlaylist("MCP".into())).await.unwrap();
    assert_eq!(a.snapshot().await.unwrap().playlists.len(), 2);
    assert_eq!(b.snapshot().await.unwrap().playlists.len(), 2);
    b.shutdown();
    a.shutdown();
}
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "Uses the unlocked native macOS vault; run explicitly on a development Mac"]
async fn fresh_native_vault_clients_share_one_owner() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("native-vault-profile");
    let (a, b) = tokio::join!(
        Session::connect(profile.clone(), tools(), false),
        Session::connect(profile.clone(), tools(), false)
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ne!(a.is_owner(), b.is_owner());
    b.execute(Command::NewPlaylist("Native vault race".into()))
        .await
        .unwrap();
    assert_eq!(a.snapshot().await.unwrap().playlists.len(), 1);
    assert_eq!(b.snapshot().await.unwrap().playlists.len(), 1);
    a.shutdown();
    b.shutdown();
    drop(a);
    drop(b);
    let namespace = hex::encode(Sha256::digest(
        canonical_profile(&profile)
            .unwrap()
            .as_os_str()
            .as_encoded_bytes(),
    ));
    for service in ["dev.yoto.desktop.library", "dev.yoto.desktop.ipc"] {
        keyring::Entry::new(service, &namespace)
            .unwrap()
            .delete_credential()
            .unwrap();
    }
}
#[tokio::test]
async fn playlist_revision_is_assigned_by_owner_and_rejects_stale_clients() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::connect(root.path().join("profile"), tools(), true)
        .await
        .unwrap();
    session
        .execute(Command::NewPlaylist("CAS".into()))
        .await
        .unwrap();
    let mut first = session.snapshot().await.unwrap().playlists.remove(0);
    let expected = first.revision;
    let mut stale = first.clone();
    first.metadata.description = "First client".into();
    first.revision = Revision(u64::MAX); // A client cannot control the canonical revision.
    let reply = session
        .execute(Command::SavePlaylist {
            draft: Box::new(first),
            expected,
        })
        .await
        .unwrap();
    assert!(matches!(reply,crate::Reply::Saved(r) if r==expected.next().unwrap()));
    stale.metadata.description = "Stale client".into();
    stale.revision = Revision(0);
    assert!(matches!(
        session
            .execute(Command::SavePlaylist {
                draft: Box::new(stale),
                expected
            })
            .await,
        Err(Failure::Conflict)
    ));
    let current = session.snapshot().await.unwrap().playlists.remove(0);
    assert_eq!(current.metadata.description, "First client");
    assert_eq!(current.revision, expected.next().unwrap());
    session.shutdown();
    assert!(Revision(u64::MAX).next().is_err());
}
#[test]
fn commit_recovery_never_requeues_post() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let service = Service::isolated(profile.clone(), tools(), [9; 32]).unwrap();
    let account = AccountId::new("a").unwrap();
    let mut j = Job {
        id: JobId::new(),
        request: JobRequest::Publish {
            account,
            snapshot: Box::new(Playlist::new("Frozen".into()).unwrap()),
        },
        state: JobState::Running {
            phase: JobPhase::Committing,
        },
        attempts: 1,
        created: 1,
        checkpoint: Some(JobPhase::Committing),
        dismissed: false,
    };
    service.db.put(Table::Job, &j.id.to_string(), &j).unwrap();
    j.id = JobId::new();
    j.state = JobState::Running {
        phase: JobPhase::Verifying {
            card: CardId::new("card1").unwrap(),
        },
    };
    service.db.put(Table::Job, &j.id.to_string(), &j).unwrap();
    drop(service);
    let recovered = Service::isolated(profile, tools(), [9; 32]).unwrap();
    assert!(
        recovered
            .snapshot()
            .unwrap()
            .jobs
            .iter()
            .all(|j| matches!(j.state, JobState::Reconciling))
    );
}
#[test]
fn rich_card_preserves_extensions_and_removes_icons() {
    let account = AccountId::new("owner").unwrap();
    let doc = serde_json::json!({"cardId":"card1","title":"Before","futureTop":{"enabled":true},"metadata":{"author":"Author","category":"stories","minAge":3,"maxAge":9,"futureMetadata":42},"content":{"playbackType":"linear","futureContent":"v2","config":{"autoadvance":"next","resumeTimeout":12,"futureConfig":7},"chapters":[{"key":"chapter1","title":"Chapter","futureChapter":true,"display":{"icon16x16":"yoto:#icon1","futureDisplay":"keep"},"tracks":[{"key":"track1","title":"Track","trackUrl":"yoto:#remote1","type":"audio","format":"mp3","duration":3.,"fileSize":123,"channels":"stereo","ambient":null,"display":{"icon16x16":"yoto:#icon2","futureDisplay":5},"events":{"onEnd":{"cmd":"repeat","futureEvent":true},"futureEventType":{}},"futureTrack":{"x":1}}]}]}});
    let mut p = crate::api::read_playlist(&doc, &account).unwrap();
    p.title = "Edited".into();
    p.chapters[0].icon = None;
    p.chapters[0].tracks[0].icon = None;
    let out = crate::api::write_playlist(&p, &account, &[], &Default::default(), None).unwrap();
    assert_eq!(out["futureTop"], doc["futureTop"]);
    assert_eq!(out["metadata"]["minAge"], 3.);
    assert_eq!(
        out["content"]["chapters"][0]["display"]["futureDisplay"],
        "keep"
    );
    assert!(
        out["content"]["chapters"][0]["display"]
            .get("icon16x16")
            .is_none()
    );
    let track = &out["content"]["chapters"][0]["tracks"][0];
    assert!(track["display"].get("icon16x16").is_none());
    assert_eq!(track["ambient"], serde_json::Value::Null);
    assert_eq!(
        track["events"],
        doc["content"]["chapters"][0]["tracks"][0]["events"]
    );
    let typed: yoto_api_generated::models::Card = serde_json::from_value(out).unwrap();
    let channels: AudioChannels = typed.content.chapters[0].tracks[0].channels.unwrap();
    assert_eq!(channels, AudioChannels::Stereo);
}
fn audio_track(key: &str, label: &str, duration: f64, bytes: i64) -> serde_json::Value {
    serde_json::json!({"key":key,"title":key,"trackUrl":format!("yoto:#{key}"),"type":"audio","format":"mp3","duration":duration,"fileSize":bytes,"channels":"stereo","overlayLabel":label})
}
/// Three chapters labelled as the contract's examples are; the second one is labelled
/// "Intro" (with a manual override) when `custom` is set, and then breaks the numbering.
fn labelled_card(custom: bool) -> serde_json::Value {
    let second = if custom { "Intro" } else { "2" };
    serde_json::json!({"cardId":"card1","title":"Card","content":{"chapters":[
        {"key":"chapter1","title":"One","overlayLabel":"1","duration":99.,"futureChapter":{"x":1},"tracks":[
            audio_track("track1a","1",3.,100),audio_track("track1b","1",4.,200)]},
        {"key":"chapter2","title":"Two","overlayLabel":second,"overlayLabelOverride":"7","duration":5.,"fileSize":500,"tracks":[
            audio_track("track2","2",5.,500)]},
        {"key":"chapter3","title":"Three","overlayLabel":"3","tracks":[
            audio_track("track3","3",6.,600)]}]}})
}
fn chapter_labels(card: &serde_json::Value) -> Vec<(String, Vec<String>)> {
    let label = |v: &serde_json::Value| v["overlayLabel"].as_str().unwrap_or("-").to_owned();
    card["content"]["chapters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let tracks = c["tracks"].as_array().unwrap();
            (label(c), tracks.iter().map(label).collect())
        })
        .collect()
}
fn labels(chapters: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    chapters
        .iter()
        .map(|(c, t)| ((*c).to_owned(), t.iter().map(|l| (*l).to_owned()).collect()))
        .collect()
}
fn written(p: &Playlist, account: &AccountId) -> serde_json::Value {
    crate::api::write_playlist(p, account, &[], &Default::default(), None).unwrap()
}
fn stream_chapter() -> Chapter {
    Chapter {
        id: ChapterId::new(),
        key: ChapterKey::fresh(),
        title: "Radio".into(),
        icon: None,
        tracks: vec![Track {
            id: TrackId::new(),
            key: TrackKey::fresh(),
            title: "Radio".into(),
            icon: None,
            media: TrackMedia::Stream {
                url: "https://radio.test/live.mp3".into(),
                format: AudioFormat::Mp3,
            },
            events: None,
            extra: Extra::new(),
        }],
        extra: Extra::new(),
    }
}
#[tokio::test]
async fn changing_a_lone_tracks_icon_publishes_it_on_the_chapter_too() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [13; 32]).unwrap();
    let mut playlist = Playlist::new("Chanson".into()).unwrap();
    playlist.chapters.push(stream_chapter());
    service.db.save_playlist(&playlist).unwrap();
    let chapter = &playlist.chapters[0];
    let image = root.path().join("icon.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255]))
        .save(&image)
        .unwrap();
    service
        .execute(Command::ImportIcon {
            path: image,
            playlist: playlist.id,
            chapter: chapter.id,
            track: Some(chapter.tracks[0].id),
        })
        .await
        .unwrap();

    let saved = service.playlist(playlist.id).unwrap();
    let Some(IconReference::Local { asset }) = saved.chapters[0].tracks[0].icon else {
        panic!("the imported icon must be stored on the track");
    };
    let account = AccountId::new("family").unwrap();
    let icons = [(asset, YotoMediaId::new("uploaded-icon").unwrap())].into();
    let document = crate::api::write_playlist(&saved, &account, &[], &icons, None).unwrap();
    let chapter = &document["content"]["chapters"][0];
    assert_eq!(chapter["display"]["icon16x16"], "yoto:#uploaded-icon");
    assert_eq!(
        chapter["tracks"][0]["display"]["icon16x16"],
        "yoto:#uploaded-icon"
    );
    assert_eq!(document["content"]["chapters"].as_array().unwrap().len(), 1);
    assert_eq!(chapter["tracks"].as_array().unwrap().len(), 1);
}
#[test]
fn an_unchanged_card_keeps_labels_and_extensions_and_recomputes_chapter_sums() {
    let account = AccountId::new("owner").unwrap();
    let doc = labelled_card(true);
    let p = crate::api::read_playlist(&doc, &account).unwrap();
    assert!(!p.chapters[0].extra.contains_key("duration"));
    assert!(p.chapters[0].extra.contains_key("futureChapter"));
    let out = written(&p, &account);
    assert_eq!(
        chapter_labels(&out),
        labels(&[("1", &["1", "1"]), ("Intro", &["2"]), ("3", &["3"])])
    );
    let chapters = &out["content"]["chapters"];
    assert_eq!(
        chapters[0]["futureChapter"],
        doc["content"]["chapters"][0]["futureChapter"]
    );
    assert_eq!(chapters[1]["overlayLabelOverride"], "7");
    let sums: Vec<_> = chapters
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["duration"].as_f64().unwrap(),
                c["fileSize"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(sums, [(7., 300), (5., 500), (6., 600)]);
}
#[test]
fn reordering_chapters_renumbers_positional_labels_only() {
    let account = AccountId::new("owner").unwrap();
    let mut p = crate::api::read_playlist(&labelled_card(true), &account).unwrap();
    let last = p.chapters[2].id;
    p.move_chapter_to(last, 0).unwrap();
    let out = written(&p, &account);
    assert_eq!(
        chapter_labels(&out),
        labels(&[("1", &["1"]), ("2", &["2", "2"]), ("Intro", &["3"])])
    );
    assert_eq!(out["content"]["chapters"][2]["overlayLabelOverride"], "7");
    assert_eq!(out["content"]["chapters"][1]["futureChapter"]["x"], 1);
}
#[test]
fn moving_a_track_recomputes_both_chapter_sums_and_renumbers_the_track() {
    let account = AccountId::new("owner").unwrap();
    let mut p = crate::api::read_playlist(&labelled_card(false), &account).unwrap();
    let (track, chapter) = (p.chapters[0].tracks[1].id, p.chapters[2].id);
    p.move_track(track, chapter, 0).unwrap();
    let out = written(&p, &account);
    assert_eq!(
        chapter_labels(&out),
        labels(&[("1", &["1"]), ("2", &["2"]), ("3", &["3", "3"])])
    );
    let chapters = &out["content"]["chapters"];
    assert_eq!(
        (
            chapters[0]["duration"].as_f64(),
            chapters[0]["fileSize"].as_i64()
        ),
        (Some(3.), Some(100))
    );
    assert_eq!(
        (
            chapters[2]["duration"].as_f64(),
            chapters[2]["fileSize"].as_i64()
        ),
        (Some(10.), Some(800))
    );
}
#[test]
fn a_moved_track_sharing_its_key_with_other_chapters_is_renumbered_from_its_own() {
    // Yoto starts track keys again in every chapter: "01" names a track in each of them.
    let account = AccountId::new("owner").unwrap();
    let doc = serde_json::json!({"cardId":"card1","title":"Card","content":{"chapters":[
        {"key":"01","title":"One","overlayLabel":"1","tracks":[audio_track("01","1",3.,100)]},
        {"key":"02","title":"Two","overlayLabel":"2","tracks":[audio_track("01","2",4.,200)]},
        {"key":"03","title":"Three","overlayLabel":"3","tracks":[audio_track("01","3",5.,300)]},
        {"key":"04","title":"Four","overlayLabel":"4","tracks":[audio_track("02","4",6.,400)]}]}});
    let mut p = crate::api::read_playlist(&doc, &account).unwrap();
    let (track, chapter) = (p.chapters[2].tracks[0].id, p.chapters[3].id);
    p.move_track(track, chapter, 1).unwrap();
    let out = written(&p, &account);
    assert_eq!(
        chapter_labels(&out),
        labels(&[("1", &["1"]), ("2", &["2"]), ("3", &["3", "3"])])
    );
}
#[test]
fn a_new_chapter_is_numbered_only_on_a_numbered_card() {
    let account = AccountId::new("owner").unwrap();
    let mut numbered = crate::api::read_playlist(&labelled_card(false), &account).unwrap();
    numbered.chapters.push(stream_chapter());
    let out = written(&numbered, &account);
    assert_eq!(
        chapter_labels(&out)[3],
        ("4".to_owned(), vec!["4".to_owned()])
    );
    assert_eq!(out["content"]["chapters"][3]["duration"], 0.);
    assert_eq!(out["content"]["chapters"][3]["fileSize"], 0);
    let mut custom = crate::api::read_playlist(&labelled_card(true), &account).unwrap();
    custom.chapters.push(stream_chapter());
    let out = written(&custom, &account);
    // Chapters and tracks are judged separately: every labelled track of this card is numbered.
    assert_eq!(
        chapter_labels(&out)[3],
        ("-".to_owned(), vec!["4".to_owned()])
    );
}
#[test]
fn a_playlist_without_a_base_card_writes_labels_as_held() {
    let account = AccountId::new("owner").unwrap();
    let mut p = crate::api::read_playlist(&labelled_card(false), &account).unwrap();
    p.origin = DraftOrigin::New;
    let last = p.chapters[2].id;
    p.move_chapter_to(last, 0).unwrap();
    p.chapters.push(stream_chapter());
    let out = written(&p, &account);
    assert_eq!(
        chapter_labels(&out),
        labels(&[
            ("3", &["3"]),
            ("1", &["1", "1"]),
            ("2", &["2"]),
            ("-", &["-"])
        ])
    );
}
#[tokio::test]
async fn upload_reservation_sends_the_digest_as_lowercase_hexadecimal() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    let digest = "9F86D081884C7D659A2FEAA0C55AD015A3BF4F1B2B0B822CD15D6C15B0F00A08";
    Mock::given(method("GET"))
        .and(path("/media/transcode/audio/uploadUrl"))
        .and(query_param("sha256", digest.to_lowercase()))
        .and(query_param("filename", "Chanson"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"upload":{"uploadId":"upload1","uploadUrl":"https://storage.test/put"}}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let reservation = api.reserve("API-TOKEN", digest, "Chanson").await.unwrap();
    assert_eq!(reservation.url.as_deref(), Some("https://storage.test/put"));
    assert!(api.reserve("API-TOKEN", "abcd", "Chanson").await.is_err());
}
#[tokio::test]
async fn upload_contract_has_no_storage_bearer_and_null_reservation() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("GET"))
        .and(path("/media/transcode/audio/uploadUrl"))
        .and(header("authorization", "Bearer API-TOKEN"))
        .and(query_param("sha256", "0".repeat(64)))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"upload":{"uploadId":"upload1","uploadUrl":null}}),
            ),
        )
        .expect(1)
        .mount(&server)
        .await;
    let reservation = api
        .reserve("API-TOKEN", &"00".repeat(32), "name")
        .await
        .unwrap();
    assert!(reservation.url.is_none());
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), b"audio").unwrap();
    Mock::given(method("PUT"))
        .and(path("/signed"))
        .and(header("content-type", "audio/mpeg"))
        .and(header("content-length", "5"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    api.put_signed(&format!("{}/signed", server.uri()), file.path(), 5)
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    let put = requests.iter().find(|r| r.method == "PUT").unwrap();
    assert!(!put.headers.contains_key("authorization"));
    Mock::given(method("GET"))
        .and(path("/media/upload/upload1/transcoded"))
        .and(query_param("loudnorm", "false"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"transcode":{"transcodedSha256":null}})),
        )
        .mount(&server)
        .await;
    assert!(matches!(
        api.ingestion("API-TOKEN", &reservation.id).await.unwrap(),
        crate::api::Ingestion::Working(_)
    ));
}
#[tokio::test]
async fn a_failed_transcode_is_reported_with_its_progress() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("GET"))
        .and(path("/media/upload/upload2/transcoded"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "transcode":{"transcodedSha256":null,"progress":{"phase":"failed","percent":37}}
        })))
        .mount(&server)
        .await;
    let upload = UploadId::new("upload2").unwrap();
    match api.ingestion("API-TOKEN", &upload).await.unwrap() {
        crate::api::Ingestion::Failed(progress) => assert_eq!(progress.percent, Some(37)),
        other @ (crate::api::Ingestion::Ready(_) | crate::api::Ingestion::Working(_)) => {
            panic!("expected a failed transcode, got {other:?}")
        }
    }
}
#[tokio::test]
async fn covers_are_converted_by_yoto_to_the_card_format() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("POST"))
        .and(path("/media/coverImage/user/me/upload"))
        .and(query_param("autoconvert", "true"))
        .and(query_param("coverType", "default"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "coverImage":{"mediaId":"cover1","mediaUrl":"https://example.test/pub/cover1"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), b"png").unwrap();
    assert_eq!(
        api.upload_cover("API-TOKEN", file.path()).await.unwrap(),
        "https://example.test/pub/cover1"
    );
}
#[test]
fn yoto_limit_refusals_become_plain_messages() {
    use crate::api::limit_message as limit;
    let cases = [
        (
            r#"{"error":{"code":"bad-request","message":"Card cannot have more than 100 tracks"}}"#,
            Some(messages::PLAYLIST_TRACKS_MAX),
        ),
        (
            "Too many tracks in content",
            Some(messages::PLAYLIST_TRACKS_MAX),
        ),
        (
            "Track duration exceeds the 60 minute limit",
            Some(messages::YOTO_TRACK_TOO_LONG),
        ),
        (
            "Audio file size exceeds maximum of 100MB",
            Some(messages::YOTO_TRACK_TOO_LARGE),
        ),
        (
            "Total duration of the card exceeds 5 hours",
            Some(messages::YOTO_PLAYLIST_TOO_LONG),
        ),
        (
            "Playlist total size is larger than 500 MB",
            Some(messages::YOTO_PLAYLIST_TOO_LARGE),
        ),
        // Naming a limit without its value, or mentioning sizes, maxima and numbers in an
        // unrelated way, does not say which limit was broken.
        ("Track exceeds the maximum duration and file size", None),
        (
            r#"{"error":{"code":"bad-request","message":"\"sha256\" must be a valid hash"}}"#,
            None,
        ),
        ("Invalid file: size limit check failed for upload 100", None),
        ("Request body exceeds the limit of 1100 MB", None),
        ("Rate limit: max 100 requests per minute", None),
        ("filename length must be at most 100 characters", None),
        ("Track title exceeds maximum length", None),
        ("Card exceeds 100 tracks and 500 MB", None),
        ("Invalid cardId", None),
        ("title is required", None),
        ("", None),
    ];
    for (body, expected) in cases {
        assert_eq!(limit(body), expected, "{body}");
    }
}
#[tokio::test]
async fn a_refused_card_names_the_limit_it_broke() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("POST"))
        .and(path("/content"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error":{"code":"bad-request","message":"Total duration exceeds the 5 hour limit"}
        })))
        .mount(&server)
        .await;
    let failure = api
        .write_card(
            "API-TOKEN",
            &serde_json::json!({"title":"T","content":{"chapters":[]}}),
        )
        .await
        .unwrap_err();
    assert!(matches!(failure, Failure::Validation(m) if m == messages::YOTO_PLAYLIST_TOO_LONG));
}
#[tokio::test]
async fn an_unexplained_refusal_keeps_what_yoto_said() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("GET"))
        .and(path("/media/transcode/audio/uploadUrl"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error":{"code":"bad-request","message":"Invalid upload: max file size check failed, see https://storage.test/x?X-Amz-Signature=secret"}
        })))
        .mount(&server)
        .await;
    let failure = api
        .reserve("API-TOKEN", &"ab".repeat(32), "Chanson")
        .await
        .unwrap_err();
    let Failure::Validation(message) = failure else {
        panic!("{failure:?}")
    };
    assert_eq!(
        messages::parse_yoto_rejected(&message),
        Some((
            400,
            Some("Invalid upload: max file size check failed, see https://storage.test/x?…")
        ))
    );
    assert!(!message.contains("secret"));
}
#[test]
fn refusal_excerpts_are_bounded_and_plain() {
    use crate::api::response_excerpt as excerpt;
    assert_eq!(excerpt(""), None);
    assert_eq!(excerpt("  plain\n text "), Some("plain text".into()));
    assert_eq!(
        excerpt(r#"{"message":"Bad title"}"#),
        Some("Bad title".into())
    );
    let long = excerpt(&"x ".repeat(400)).unwrap();
    assert_eq!(long.chars().count(), 300);
    assert!(long.ends_with('…'));
    assert_eq!(
        messages::parse_yoto_rejected(&messages::yoto_rejected(422, None)),
        Some((422, None))
    );
}
#[test]
fn players_are_shown_under_their_given_name() {
    use crate::api::device_name;
    let device = |value: serde_json::Value| -> yoto_api_generated::models::DeviceInfo {
        serde_json::from_value(value).unwrap()
    };
    let base = |name: &str| serde_json::json!({"deviceId":"t2iumaiU2bEmyQJ4JSXZQZPh","name":name,"online":true,"description":"late.smoke"});
    assert_eq!(
        device_name(&device(base("Chambre  de Léa"))),
        "Chambre de Léa"
    );
    assert_eq!(device_name(&device(base(""))), "t2iumaiU2bEmyQJ4JSXZQZPh");
    assert_eq!(
        device_name(&device(base("t2iumaiU2bEmyQJ4JSXZQZPh"))),
        "t2iumaiU2bEmyQJ4JSXZQZPh"
    );
    let mut named = base("t2iumaiU2bEmyQJ4JSXZQZPh");
    named["displayName"] = serde_json::json!("Salon");
    assert_eq!(device_name(&device(named)), "Salon");
}
#[test]
fn retry_after_accepts_seconds_and_dates_within_bounds() {
    use crate::api::retry_after_seconds as wait;
    use std::time::Duration;
    let now = httpdate::parse_http_date("Tue, 13 Oct 2026 10:00:00 GMT").unwrap();
    assert_eq!(wait(Some("120"), now), 120);
    assert_eq!(wait(Some(" 7 "), now), 7);
    assert_eq!(wait(Some("0"), now), 1);
    assert_eq!(wait(Some("86400"), now), 300);
    assert_eq!(wait(Some("Tue, 13 Oct 2026 10:01:30 GMT"), now), 90);
    assert_eq!(wait(Some("Tue, 13 Oct 2026 09:00:00 GMT"), now), 1);
    assert_eq!(wait(Some("Wed, 14 Oct 2026 10:00:00 GMT"), now), 300);
    assert_eq!(wait(Some("soon"), now), 30);
    assert_eq!(wait(Some("-5"), now), 30);
    assert_eq!(wait(None, now), 30);
    let later = now + Duration::from_millis(400);
    assert_eq!(wait(Some("Tue, 13 Oct 2026 10:00:10 GMT"), later), 10);
}
#[tokio::test]
async fn a_rate_limited_request_waits_as_long_as_yoto_asks() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    Mock::given(method("GET"))
        .and(path("/device-v2/devices/mine"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "75"))
        .mount(&server)
        .await;
    let failure = api.devices("API-TOKEN").await.unwrap_err();
    assert!(matches!(
        failure,
        Failure::RateLimit {
            retry_after_seconds: 75
        }
    ));
}
#[test]
fn upload_time_grows_with_the_file_within_bounds() {
    use crate::api::upload_timeout;
    use std::time::Duration;
    assert_eq!(upload_timeout(5), Duration::from_secs(5 * 60));
    assert_eq!(upload_timeout(40_000_000), Duration::from_secs(800));
    assert_eq!(upload_timeout(100_000_000), Duration::from_secs(2000));
    assert_eq!(upload_timeout(u64::MAX), Duration::from_secs(45 * 60));
}
#[test]
fn mcp_redacts_capabilities() {
    let value = crate::bridge::sanitize(
        serde_json::json!({"refresh_token":"secret","nested":{"uploadUrl":"https://example.test?X-Amz-Signature=secret"},"url":"https://example.test?X-Amz-Credential=secret","id":"opaque"}),
    );
    let text = value.to_string();
    assert!(!text.contains("secret"));
    assert_eq!(value["id"], "opaque");
}
#[cfg(unix)]
#[test]
fn child_timeout_kills_descendants_and_cancellation_is_typed() {
    use std::sync::{Arc, atomic::AtomicBool};
    let mut cmd = std::process::Command::new("/bin/sh");
    // `wait $!` names the child: a bare `wait` in macOS's sh can return before the
    // background job is registered, ending the script cleanly before the timeout.
    cmd.args(["-c", "sleep 60 & wait $!"]);
    let start = std::time::Instant::now();
    let output = crate::process::output(cmd, 1024, std::time::Duration::from_millis(100)).unwrap();
    assert!(!output.status.success());
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    let flag = Arc::new(AtomicBool::new(true));
    let _guard = crate::process::OperationGuard::install(flag);
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", "sleep 60"]);
    let cancelled = crate::process::output(cmd, 1024, std::time::Duration::from_secs(10));
    assert!(
        matches!(cancelled, Err(Failure::Cancelled)),
        "{:?}",
        cancelled.map(|o| o.status)
    );
}

pub(crate) fn catalogue_fixture(
    service: &std::sync::Arc<Service>,
    asset: AssetId,
    title: &str,
) -> (MediaItem, MediaRecipe) {
    let media = MediaItem {
        id: MediaId::new(),
        title: title.into(),
        author: "Author".into(),
        tags: vec![],
        original: asset,
        info: AudioInfo {
            duration: MediaTime::from_seconds(6.).unwrap(),
            bytes: 100,
            codec: "mp3".into(),
            sample_rate: 44100,
            channels: 2,
        },
        provenance: Provenance::LocalFile {
            name: "fixture.mp3".into(),
        },
        recipes: vec![],
        icon: None,
        chapters: vec![],
    };
    service
        .db
        .put(Table::Media, &media.id.to_string(), &media)
        .unwrap();
    let recipe = MediaRecipe {
        id: RecipeId::new(),
        media: media.id,
        original: asset,
        trim: TrimRange::new(MediaTime::ZERO, media.info.duration, media.info.duration).unwrap(),
        normalization: Normalization::Preserve,
        result: None,
        info: None,
        tool_version: "fixture".into(),
        part: None,
    };
    service.db.add_recipe(&recipe).unwrap();
    (media, recipe)
}
#[tokio::test]
async fn deletion_reference_policy_shared_original_and_failed_import_orphans() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [11; 32]).unwrap();
    let input = root.path().join("audio");
    std::fs::write(&input, b"encrypted source fixture").unwrap();
    let asset = service.store.put(&input, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &asset.id.to_string(), &asset)
        .unwrap();
    let (a, recipe) = catalogue_fixture(&service, asset.id, "A");
    let (b, _) = catalogue_fixture(&service, asset.id, "B shared original");
    let mut p = Playlist::new("References A".into()).unwrap();
    p.add_media(&a, recipe.id).unwrap();
    service.db.save_playlist(&p).unwrap();
    assert!(
        service
            .execute(Command::DeleteMedia {
                media: a.id,
                policy: ReferencePolicy::RejectReferenced
            })
            .await
            .is_err()
    );
    service
        .execute(Command::DeleteMedia {
            media: a.id,
            policy: ReferencePolicy::RemovePlaylistTracks,
        })
        .await
        .unwrap();
    assert!(
        service
            .db
            .get::<MediaItem>(Table::Media, &a.id.to_string())
            .unwrap()
            .is_none()
    );
    assert!(service.playlist(p.id).unwrap().chapters.is_empty());
    assert_eq!(
        std::fs::read(service.store.materialize(&asset).unwrap().path()).unwrap(),
        b"encrypted source fixture"
    );
    let orphan = service.store.put(&input, "mp3").unwrap(); // Failed acquisition persisted a file before committing any record.
    service.execute(Command::CollectGarbage).await.unwrap();
    assert!(service.store.materialize(&orphan).is_err());
    assert!(service.store.materialize(&asset).is_ok());
    service
        .execute(Command::DeleteMedia {
            media: b.id,
            policy: ReferencePolicy::RejectReferenced,
        })
        .await
        .unwrap();
    assert!(service.store.materialize(&asset).is_err());
}
#[tokio::test]
async fn batch_deletion_keeps_referenced_media_and_deletes_the_rest() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [12; 32]).unwrap();
    let input = root.path().join("audio");
    std::fs::write(&input, b"encrypted source fixture").unwrap();
    let asset = service.store.put(&input, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &asset.id.to_string(), &asset)
        .unwrap();
    let (used, recipe) = catalogue_fixture(&service, asset.id, "In a playlist");
    let (free, _) = catalogue_fixture(&service, asset.id, "Unused");
    let mut p = Playlist::new("Keeps one".into()).unwrap();
    p.add_media(&used, recipe.id).unwrap();
    service.db.save_playlist(&p).unwrap();
    let reply = service
        .execute(Command::DeleteMediaBatch {
            media: vec![used.id, free.id],
            policy: ReferencePolicy::RejectReferenced,
        })
        .await
        .unwrap();
    let Reply::Data(counts) = reply else {
        panic!("batch deletion reports its counts");
    };
    assert_eq!(counts["deleted"], 1);
    assert_eq!(counts["kept"], 1);
    let exists = |id: MediaId| {
        service
            .db
            .get::<MediaItem>(Table::Media, &id.to_string())
            .unwrap()
            .is_some()
    };
    assert!(exists(used.id));
    assert!(!exists(free.id));
    assert_eq!(service.playlist(p.id).unwrap().chapters.len(), 1);
}
#[tokio::test]
async fn ten_thousand_catalogue_rows_page_across_bounded_ipc_and_aliases_share_owner() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let service = Service::isolated(profile.clone(), tools(), [41; 32]).unwrap();
    let file = root.path().join("asset");
    std::fs::write(&file, b"audio fixture").unwrap();
    let asset = service.store.put(&file, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &asset.id.to_string(), &asset)
        .unwrap();
    for index in 0..10_000 {
        let media = MediaItem {
            id: MediaId::new(),
            title: format!("Media {index}"),
            author: "A".repeat(120),
            tags: vec!["capacity".repeat(30)],
            original: asset.id,
            info: AudioInfo {
                duration: MediaTime::from_seconds(6.).unwrap(),
                bytes: 13,
                codec: "mp3".into(),
                sample_rate: 44100,
                channels: 2,
            },
            provenance: Provenance::LocalFile {
                name: "fixture.mp3".into(),
            },
            recipes: vec![],
            icon: None,
            chapters: vec![],
        };
        service
            .db
            .put(Table::Media, &media.id.to_string(), &media)
            .unwrap();
        let job = Job {
            id: JobId::new(),
            request: JobRequest::Import {
                selection: ImportSelection::LocalFile {
                    path: "fixture".into(),
                },
            },
            state: JobState::Completed {
                output: JobOutput::Imported { media: media.id },
            },
            attempts: 1,
            created: 0,
            checkpoint: None,
            dismissed: false,
        };
        service
            .db
            .put(Table::Job, &job.id.to_string(), &job)
            .unwrap();
    }
    assert!(
        serde_json::to_vec(&service.snapshot().unwrap())
            .unwrap()
            .len()
            > 4_000_000
    );
    let ipc = bridge::start(service.clone(), profile.clone(), true).unwrap();
    let alias = profile.join("..").join("profile");
    assert_eq!(
        canonical_profile(&alias).unwrap(),
        canonical_profile(&profile).unwrap()
    );
    let proxy = Session::connect(alias, tools(), true).await.unwrap();
    assert!(!proxy.is_owner());
    let snapshot = proxy.snapshot().await.unwrap();
    assert_eq!(snapshot.media.len(), 10_000);
    assert_eq!(snapshot.jobs.len(), 10_000);
    let delta = proxy.interface_changes(vec![]).await.unwrap();
    let mut ui = Snapshot::default();
    let revisions = delta.apply(&mut ui);
    assert_eq!(ui.media.len(), 10_000);
    assert_eq!(ui.jobs.len(), 200);
    assert!(
        proxy
            .interface_changes(revisions.clone())
            .await
            .unwrap()
            .parts
            .is_empty()
    );
    let mut changed = snapshot.jobs[0].clone();
    changed.state = JobState::Cancelled;
    service
        .db
        .put(Table::Job, &changed.id.to_string(), &changed)
        .unwrap();
    let update = proxy.interface_changes(revisions).await.unwrap();
    assert!(!update.parts.iter().any(|part| matches!(
        part,
        crate::projection::InterfacePart::Media(_) | crate::projection::InterfacePart::Recipes(_)
    )));
    assert!(serde_json::to_vec(&update).unwrap().len() < 200_000);
    let Reply::Data(page) = proxy
        .execute(Command::JobsPage {
            offset: 9800,
            limit: 200,
        })
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(page.as_array().unwrap().len(), 200);
    let revision = proxy.revision().await.unwrap();
    proxy
        .execute(Command::NewPlaylist("From proxy".into()))
        .await
        .unwrap();
    assert_ne!(proxy.revision().await.unwrap(), revision);
    assert_eq!(proxy.snapshot().await.unwrap().playlists.len(), 1);
    ipc.abort();
}
#[test]
fn complete_encrypted_backup_restores_assets_with_recovery_and_detects_tamper() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [17; 32]).unwrap();
    let source = root.path().join("audio");
    std::fs::write(&source, b"original audio bytes").unwrap();
    let asset = service.store.put(&source, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &asset.id.to_string(), &asset)
        .unwrap();
    let (media, _) = catalogue_fixture(&service, asset.id, "Portable");
    let destination = root.path().join("backup");
    let recovery = hex::encode([71; 32]);
    crate::recovery::backup(&service.db, &service.store, &destination, &recovery).unwrap();
    assert!(
        !std::fs::read(destination.join("catalogue.db"))
            .unwrap()
            .starts_with(b"SQLite format 3")
    );
    assert!(
        !String::from_utf8_lossy(&std::fs::read(destination.join("manifest.ybk")).unwrap())
            .contains(&hex::encode([17; 32]))
    );
    assert!(
        crate::recovery::restore(
            &destination,
            &root.path().join("wrong"),
            &hex::encode([72; 32]),
            false
        )
        .is_err()
    );
    let restored = root.path().join("restored");
    crate::recovery::restore(&destination, &restored, &recovery, false).unwrap();
    let db = Database::open(&restored.join("catalogue.db"), &[17; 32]).unwrap();
    assert_eq!(
        db.get::<MediaItem>(Table::Media, &media.id.to_string())
            .unwrap()
            .unwrap()
            .title,
        "Portable"
    );
    let store = AssetStore::new(restored, [17; 32]).unwrap();
    assert_eq!(
        std::fs::read(store.materialize(&asset).unwrap().path()).unwrap(),
        b"original audio bytes"
    );
    std::fs::write(destination.join("catalogue.db"), b"altered").unwrap();
    assert!(
        crate::recovery::restore(
            &destination,
            &root.path().join("tampered"),
            &recovery,
            false
        )
        .is_err()
    );
}
#[test]
fn migration_failure_keeps_v1_and_recoverable_encrypted_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    std::fs::create_dir(&profile).unwrap();
    let path = profile.join("catalogue.db");
    let key = [29; 32];
    let c = rusqlite::Connection::open(&path).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", hex::encode(key)))
        .unwrap();
    c.execute_batch(include_str!("../../../db/migrations/001.sql"))
        .unwrap();
    let store = AssetStore::new(profile.clone(), key).unwrap();
    let original = root.path().join("original");
    std::fs::write(&original, b"v1 original audio bytes").unwrap();
    let asset = store.put(&original, "mp3").unwrap();
    let media = MediaItem {
        id: MediaId::new(),
        title: "V1 representative".into(),
        author: "Owner".into(),
        tags: vec!["preserve".into()],
        original: asset.id,
        info: AudioInfo {
            duration: MediaTime::from_seconds(6.).unwrap(),
            bytes: 23,
            codec: "mp3".into(),
            sample_rate: 44100,
            channels: 1,
        },
        provenance: Provenance::LocalFile {
            name: "original.mp3".into(),
        },
        recipes: vec![RecipeId::new()],
        icon: None,
        chapters: vec![],
    };
    let recipe = MediaRecipe {
        id: media.recipes[0],
        media: media.id,
        original: asset.id,
        trim: TrimRange::new(MediaTime::ZERO, media.info.duration, media.info.duration).unwrap(),
        normalization: Normalization::Preserve,
        result: None,
        info: None,
        tool_version: "v1".into(),
        part: None,
    };
    for (table, id, value) in [
        (
            "assets",
            asset.id.to_string(),
            serde_json::to_value(&asset).unwrap(),
        ),
        (
            "media_items",
            media.id.to_string(),
            serde_json::to_value(&media).unwrap(),
        ),
        (
            "recipes",
            recipe.id.to_string(),
            serde_json::to_value(&recipe).unwrap(),
        ),
    ] {
        c.execute(
            &format!("INSERT INTO {table}(id,payload) VALUES(?1,?2)"),
            rusqlite::params![
                id,
                serde_json::to_string(&serde_json::json!({"version":1,"value":value})).unwrap()
            ],
        )
        .unwrap();
    }
    drop(c);

    assert!(
        Database::open_injected_upgrade(
            &path,
            &key,
            "CREATE TABLE failure_test(id); SELECT missing_function();"
        )
        .is_err()
    );
    let c = rusqlite::Connection::open(&path).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", hex::encode(key)))
        .unwrap();
    assert_eq!(
        c.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        1
    );
    drop(c);
    let backup = std::fs::read_dir(profile.join("backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let restored = root.path().join("restored");
    crate::recovery::restore(&backup, &restored, &hex::encode(key), false).unwrap();
    let restored_db = Database::open(&restored.join("catalogue.db"), &key).unwrap();
    restored_db.verify().unwrap();
    assert_eq!(
        restored_db.list::<MediaItem>(Table::Media).unwrap()[0].id,
        media.id
    );
    assert_eq!(
        restored_db.list::<MediaRecipe>(Table::Recipe).unwrap()[0].id,
        recipe.id
    );
    let restored_store = AssetStore::new(restored, key).unwrap();
    assert_eq!(
        std::fs::read(restored_store.materialize(&asset).unwrap().path()).unwrap(),
        b"v1 original audio bytes"
    );
    Database::open(&path, &key).unwrap().verify().unwrap();
}
#[test]
fn media_and_imports_from_a_source_no_longer_offered_still_open() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    std::fs::create_dir(&profile).unwrap();
    let path = profile.join("catalogue.db");
    let key = [31; 32];
    let c = rusqlite::Connection::open(&path).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", hex::encode(key)))
        .unwrap();
    c.execute_batch(include_str!("../../../db/migrations/001.sql"))
        .unwrap();
    c.execute_batch(include_str!("../../../db/migrations/002.sql"))
        .unwrap();
    let store = AssetStore::new(profile.clone(), key).unwrap();
    let original = root.path().join("original");
    std::fs::write(&original, b"audio").unwrap();
    let asset = store.put(&original, "audio").unwrap();
    let media = MediaItem {
        id: MediaId::new(),
        title: "Berceuse".into(),
        author: String::new(),
        tags: vec![],
        original: asset.id,
        info: AudioInfo {
            duration: MediaTime::from_seconds(3.).unwrap(),
            bytes: 5,
            codec: "opus".into(),
            sample_rate: 48000,
            channels: 2,
        },
        provenance: Provenance::LocalFile {
            name: "berceuse.mp3".into(),
        },
        recipes: vec![],
        icon: None,
        chapters: vec![],
    };
    let local = MediaItem {
        id: MediaId::new(),
        ..media.clone()
    };
    let mut stored_media = serde_json::to_value(&media).unwrap();
    stored_media["provenance"] = serde_json::json!({"Stream":{"url":"https://example.com/a"}});
    let import = |path: &str| Job {
        id: JobId::new(),
        request: JobRequest::Import {
            selection: ImportSelection::LocalFile { path: path.into() },
        },
        state: JobState::Queued,
        attempts: 0,
        created: 0,
        checkpoint: None,
        dismissed: false,
    };
    let kept = import("/musique/berceuse.mp3");
    let encode = Job {
        id: JobId::new(),
        request: JobRequest::Encode {
            recipe: RecipeId::new(),
        },
        ..kept.clone()
    };
    let gone = import("unused");
    let mut stored_gone = serde_json::to_value(&gone).unwrap();
    stored_gone["request"]["Import"]["selection"] =
        serde_json::json!({"Stream":{"url":"https://example.com/a"}});
    for (table, id, value) in [
        (
            "assets",
            asset.id.to_string(),
            serde_json::to_value(&asset).unwrap(),
        ),
        ("media_items", media.id.to_string(), stored_media),
        (
            "media_items",
            local.id.to_string(),
            serde_json::to_value(&local).unwrap(),
        ),
        (
            "jobs",
            kept.id.to_string(),
            serde_json::to_value(&kept).unwrap(),
        ),
        (
            "jobs",
            encode.id.to_string(),
            serde_json::to_value(&encode).unwrap(),
        ),
        ("jobs", gone.id.to_string(), stored_gone),
    ] {
        c.execute(
            &format!("INSERT INTO {table}(id,payload) VALUES(?1,?2)"),
            rusqlite::params![
                id,
                serde_json::to_string(&serde_json::json!({"version":1,"value":value})).unwrap()
            ],
        )
        .unwrap();
    }
    drop(c);
    let db = Database::open(&path, &key).unwrap();
    let migrated = db.list::<MediaItem>(Table::Media).unwrap();
    let name = |item: &MediaItem| {
        let Provenance::LocalFile { name } = &item.provenance;
        name.clone()
    };
    assert_eq!(migrated.len(), 2);
    assert_eq!(
        (migrated[0].id, name(&migrated[0])),
        (media.id, String::new())
    );
    assert_eq!(migrated[0].title, "Berceuse");
    assert_eq!(
        (migrated[1].id, name(&migrated[1])),
        (local.id, "berceuse.mp3".into())
    );
    let jobs: Vec<JobId> = db
        .list::<Job>(Table::Job)
        .unwrap()
        .into_iter()
        .map(|job| job.id)
        .collect();
    assert_eq!(jobs, vec![kept.id, encode.id]);
    db.verify().unwrap();
    assert!(profile.join("backups").read_dir().unwrap().next().is_some());
}
#[test]
fn shortcuts_patch_preserves_unedited_template_mode_and_extensions() {
    let original = serde_json::json!({"versionId":"v","custom":9,"modes":{"customMode":{"x":1},"day":{"modeFlag":true,"content":[{"cmd":"track-play","params":{"card":"day","chapter":"c","track":"t"}}]},"night":{"modeFlag":false,"content":[{"cmd":"track-play","params":{"card":"template:night","chapter":"c","track":"t","custom":5}}]}}});
    let old = serde_json::from_value(original.clone()).unwrap();
    let unchanged = crate::api::patch_shortcuts(Some(&old), None, None).unwrap();
    assert_eq!(
        serde_json::to_value(unchanged).unwrap()["shortcuts"],
        original
    );
    let patched = crate::api::patch_shortcuts(
        Some(&old),
        Some(vec![Shortcut {
            card: CardId::new("new-day").unwrap(),
            chapter: ChapterKey::new("c").unwrap(),
            track: TrackKey::new("t").unwrap(),
        }]),
        None,
    )
    .unwrap();
    let data = serde_json::to_value(patched).unwrap();
    assert_eq!(
        data["shortcuts"]["modes"]["night"],
        original["modes"]["night"]
    );
    assert_eq!(data["shortcuts"]["modes"]["day"]["modeFlag"], true);
    let cleared = crate::api::patch_shortcuts(Some(&old), None, Some(vec![])).unwrap();
    assert_eq!(
        serde_json::to_value(cleared).unwrap()["shortcuts"]["modes"]["night"]["content"],
        serde_json::json!([])
    );
}
#[test]
fn helper_manifest_is_required_before_execution_and_checks_dependency_hashes() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let target = "x86_64-pc-windows-msvc";
    let mut files = serde_json::Map::new();
    for name in [
        "ffmpeg.exe",
        "ffprobe.exe",
        "avcodec-63.dll",
        "avformat-63.dll",
        "avutil-61.dll",
        "avfilter-12.dll",
        "avdevice-63.dll",
        "swresample-7.dll",
        "swscale-10.dll",
    ] {
        std::fs::write(root.path().join(name), name).unwrap();
        files.insert(
            name.into(),
            serde_json::json!(hex::encode(Sha256::digest(name.as_bytes()))),
        );
    }
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({"target":target,"files":files,"links":{}})).unwrap(),
    )
    .unwrap();
    crate::media::verify_manifest(root.path(), target).unwrap();
    assert!(crate::media::verify_manifest(root.path(), "aarch64-apple-darwin").is_err());
    std::fs::write(root.path().join("avcodec-63.dll"), b"altered").unwrap();
    assert!(crate::media::verify_manifest(root.path(), target).is_err());
    std::fs::remove_file(root.path().join("ffprobe.exe")).unwrap();
    assert!(crate::media::verify_manifest(root.path(), target).is_err());
}
#[tokio::test]
async fn group_rename_keeps_duplicates_and_wire_order_and_explicit_reorder_round_trips() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::*};
    let server = MockServer::start().await;
    let mut api = crate::api::YotoGateway::new().unwrap();
    api.host = server.uri();
    let id = GroupId::new("ordered-group").unwrap();
    let cards = ["z", "a", "m", "a"]
        .map(|c| CardId::new(c).unwrap())
        .to_vec();
    Mock::given(method("GET")).and(path("/card/family/library/groups/ordered-group")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id":"ordered-group","name":"Original","items":[{"contentId":"z"},{"contentId":"a"},{"contentId":"m"},{"contentId":"a"}]}))).mount(&server).await;
    for (name, order) in [
        ("Renamed", cards.clone()),
        (
            "Reordered",
            vec![
                cards[2].clone(),
                cards[0].clone(),
                cards[1].clone(),
                cards[3].clone(),
            ],
        ),
    ] {
        Mock::given(method("PUT")).and(path("/card/family/library/groups/ordered-group")).and(body_json(serde_json::json!({"name":name,"items":order.iter().map(|card|serde_json::json!({"contentId":card})).collect::<Vec<_>>()}))).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id":"ordered-group"}))).expect(1).mount(&server).await;
        api.save_group("test", Some(&id), name, &order, None)
            .await
            .unwrap();
    }
}
#[test]
fn full_settings_patch_validates_once_preserves_open_values_and_unmanaged_fields() {
    let original = serde_json::json!({"alarms":[{"unknownAlarm":true}],"unmanaged":{"preserve":1},"clockFace":"old","locale":"old","hourFormat":"old","dayDisplayBrightness":"old","nightDisplayBrightness":"old","displayDimBrightness":"old","dayYotoDaily":"old","nightYotoDaily":"old","dayYotoRadio":"old","nightYotoRadio":"old","volumeLevel":"old","bluetoothEnabled":"old"});
    let baseline = serde_json::json!({"name":"Device","dayTime":"07:30","nightTime":"22:01","maxVolumeLimit":"16","nightMaxVolumeLimit":"16","ambientColour":"#ff3900","nightAmbientColour":"#ff0000","displayDimTimeout":"60","shutdownTimeout":"3600","repeatAll":false,"btHeadphonesEnabled":true,"headphonesVolumeLimited":false});
    for field in [
        "clockFace",
        "locale",
        "hourFormat",
        "dayDisplayBrightness",
        "nightDisplayBrightness",
        "displayDimBrightness",
        "dayYotoDaily",
        "nightYotoDaily",
        "dayYotoRadio",
        "nightYotoRadio",
        "volumeLevel",
        "bluetoothEnabled",
    ] {
        let mut data = baseline.clone();
        data[field] = serde_json::json!("future-open-value");
        let patch: DeviceConfiguration = serde_json::from_value(data).unwrap();
        let output = crate::api::patch_device_config(
            serde_json::from_value(original.clone()).unwrap(),
            &patch,
        )
        .unwrap();
        let config = serde_json::to_value(output).unwrap()["config"].clone();
        assert_eq!(config[field], "future-open-value");
        for other in original
            .as_object()
            .unwrap()
            .keys()
            .filter(|other| *other != field)
        {
            assert_eq!(config[other], original[other]);
        }
    }
    for (field, value) in [
        ("dayTime", "25:10"),
        ("nightTime", "07:99"),
        ("ambientColour", "#xyzxyz"),
        ("maxVolumeLimit", "-1"),
        ("shutdownTimeout", "NaN"),
    ] {
        let mut data = baseline.clone();
        data[field] = serde_json::json!(value);
        let patch: DeviceConfiguration = serde_json::from_value(data).unwrap();
        assert!(patch.validate().is_err());
        assert!(
            crate::api::patch_device_config(
                yoto_api_generated::models::DeviceSettings::new(),
                &patch
            )
            .is_err()
        );
    }
}
#[tokio::test]
async fn long_media_is_added_as_reused_parts_and_removed_with_its_version() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [13; 32]).unwrap();
    let input = root.path().join("audio");
    std::fs::write(&input, b"long source fixture").unwrap();
    let asset = service.store.put(&input, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &asset.id.to_string(), &asset)
        .unwrap();
    let (mut media, _) = catalogue_fixture(&service, asset.id, "Livre audio");
    media.info.duration = MediaTime::from_seconds(7_200.).unwrap();
    service
        .db
        .put(Table::Media, &media.id.to_string(), &media)
        .unwrap();
    let version = MediaRecipe {
        id: RecipeId::new(),
        media: media.id,
        original: asset.id,
        trim: TrimRange::new(MediaTime::ZERO, media.info.duration, media.info.duration).unwrap(),
        normalization: Normalization::Loudness,
        result: None,
        info: None,
        tool_version: "fixture".into(),
        part: None,
    };
    service.db.add_recipe(&version).unwrap();
    let playlist = Playlist::new("Soirée".into()).unwrap();
    service.db.save_playlist(&playlist).unwrap();
    for _ in 0..2 {
        service
            .execute(Command::AddMedia {
                playlist: playlist.id,
                media: vec![(media.id, version.id)],
                part_title: None,
                mark_title: None,
                chapter: None,
            })
            .await
            .unwrap();
    }
    let saved = service.playlist(playlist.id).unwrap();
    let parts = |chapter: &Chapter| -> Vec<RecipeId> {
        chapter
            .tracks
            .iter()
            .map(|t| match t.media {
                TrackMedia::Local { recipe, .. } => recipe,
                TrackMedia::RemoteAudio { .. } | TrackMedia::Stream { .. } => panic!("local"),
            })
            .collect()
    };
    assert_eq!(saved.chapters.len(), 2);
    assert_eq!(
        saved.chapters[0].tracks[2].title,
        "Livre audio — partie 3/3"
    );
    // Adding it again reuses the same parts, so nothing is prepared or uploaded twice.
    assert_eq!(parts(&saved.chapters[0]), parts(&saved.chapters[1]));
    let first = parts(&saved.chapters[0]);
    for (index, id) in first.iter().enumerate() {
        let part = service.recipe(*id).unwrap();
        assert_eq!(part.normalization, Normalization::Loudness);
        assert_eq!(part.trim.duration().seconds(), 2_400.);
        assert_eq!(part.part.unwrap().index as usize, index + 1);
    }
    // Parts are not versions a person picks.
    assert!(
        service
            .media(media.id)
            .unwrap()
            .recipes
            .iter()
            .all(|id| !first.contains(id))
    );
    service
        .execute(Command::DeleteRecipe {
            recipe: version.id,
            policy: ReferencePolicy::RemovePlaylistTracks,
        })
        .await
        .unwrap();
    assert!(service.playlist(playlist.id).unwrap().chapters.is_empty());
    assert!(first.iter().all(|id| service.recipe(*id).is_err()));
}
#[tokio::test]
async fn marked_chapters_become_one_chapter_of_tracks_cut_at_the_marks() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [14; 32]).unwrap();
    let input = root.path().join("audio");
    std::fs::write(&input, b"story source fixture").unwrap();
    let asset = service.store.put(&input, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &asset.id.to_string(), &asset)
        .unwrap();
    let (mut media, original) = catalogue_fixture(&service, asset.id, "Histoire");
    media.info.duration = MediaTime::from_seconds(600.).unwrap();
    media.recipes = vec![original.id];
    service
        .db
        .put(Table::Media, &media.id.to_string(), &media)
        .unwrap();
    let whole = TrimRange::new(MediaTime::ZERO, media.info.duration, media.info.duration).unwrap();
    service
        .db
        .put(
            Table::Recipe,
            &original.id.to_string(),
            &MediaRecipe {
                trim: whole,
                ..original.clone()
            },
        )
        .unwrap();
    let at = |s: f64| MediaTime::from_seconds(s).unwrap();
    let mark = |s: f64, title: &str| MediaChapter {
        start: at(s),
        title: title.into(),
    };
    // Marks out of order are refused and leave the media as it was.
    assert!(
        service
            .execute(Command::SetMediaChapters {
                media: media.id,
                chapters: vec![mark(0., ""), mark(400., ""), mark(200., "")],
            })
            .await
            .is_err()
    );
    assert!(service.media(media.id).unwrap().chapters.is_empty());
    service
        .execute(Command::SetMediaChapters {
            media: media.id,
            chapters: vec![mark(0., ""), mark(200., "Le milieu"), mark(400., "")],
        })
        .await
        .unwrap();
    assert_eq!(service.media(media.id).unwrap().chapters.len(), 3);
    let playlist = Playlist::new("Soirée".into()).unwrap();
    service.db.save_playlist(&playlist).unwrap();
    service
        .execute(Command::AddMedia {
            playlist: playlist.id,
            media: vec![(media.id, original.id)],
            part_title: None,
            mark_title: None,
            chapter: None,
        })
        .await
        .unwrap();
    // One chapter named like the media, one track per mark: named as given or numbered.
    let saved = service.playlist(playlist.id).unwrap();
    assert_eq!(saved.chapters.len(), 1);
    assert_eq!(saved.chapters[0].title, "Histoire");
    let titles: Vec<_> = saved.chapters[0]
        .tracks
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(titles, ["Partie 1", "Le milieu", "Partie 3"]);
    let recipe = |track: &Track| match track.media {
        TrackMedia::Local { recipe, .. } => service.recipe(recipe).unwrap(),
        TrackMedia::RemoteAudio { .. } | TrackMedia::Stream { .. } => panic!("local"),
    };
    let middle = recipe(&saved.chapters[0].tracks[1]);
    assert_eq!(
        (middle.trim.start(), middle.trim.end()),
        (at(200.), at(400.))
    );
    assert_eq!(middle.part.unwrap().count, 3);
    // A trimmed version keeps only the marks inside it, and joins a named chapter.
    let Reply::Prepared(cut) = service
        .execute(Command::Prepare {
            media: media.id,
            trim: TrimRange::new(at(300.), at(500.), media.info.duration).unwrap(),
            normalization: Normalization::Preserve,
        })
        .await
        .unwrap()
    else {
        panic!("a prepared version");
    };
    let target = saved.chapters[0].key.clone();
    service
        .execute(Command::AddMedia {
            playlist: playlist.id,
            media: vec![(media.id, cut)],
            part_title: Some("{title} — part {part} of {parts}".into()),
            mark_title: Some("Part {part} of {parts}".into()),
            chapter: Some(target),
        })
        .await
        .unwrap();
    let saved = service.playlist(playlist.id).unwrap();
    assert_eq!(saved.chapters.len(), 1);
    let joined: Vec<_> = saved.chapters[0]
        .tracks
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(
        joined,
        [
            "Partie 1",
            "Le milieu",
            "Partie 3",
            "Le milieu",
            "Part 2 of 2"
        ]
    );
    let tail = recipe(&saved.chapters[0].tracks[4]);
    assert_eq!((tail.trim.start(), tail.trim.end()), (at(400.), at(500.)));
    // Added once more on its own, the marked media is one new chapter, not several.
    service
        .execute(Command::AddMedia {
            playlist: playlist.id,
            media: vec![(media.id, original.id)],
            part_title: None,
            mark_title: Some("Chapitre {part}".into()),
            chapter: None,
        })
        .await
        .unwrap();
    let saved = service.playlist(playlist.id).unwrap();
    assert_eq!(saved.chapters.len(), 2);
    let again: Vec<_> = saved.chapters[1]
        .tracks
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(again, ["Chapitre 1", "Le milieu", "Chapitre 3"]);
    // A chapter that is not in the playlist cannot receive media.
    assert!(matches!(
        service
            .execute(Command::AddMedia {
                playlist: playlist.id,
                media: vec![(media.id, original.id)],
                part_title: None,
                mark_title: None,
                chapter: Some(ChapterKey::fresh()),
            })
            .await,
        Err(Failure::Validation(m)) if m == messages::DESTINATION_ABSENT
    ));
}
#[tokio::test]
async fn finished_tasks_leave_the_activity_list_but_stay_recorded() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [5; 32]).unwrap();
    let job = |state| Job {
        id: JobId::new(),
        request: JobRequest::Import {
            selection: ImportSelection::LocalFile {
                path: "missing.mp3".into(),
            },
        },
        state,
        attempts: 1,
        created: 0,
        checkpoint: None,
        dismissed: false,
    };
    let failed = job(JobState::Failed {
        failure: Failure::Connection,
    });
    let running = job(JobState::Running {
        phase: JobPhase::Acquiring,
    });
    for j in [&failed, &running] {
        service.db.put(Table::Job, &j.id.to_string(), j).unwrap();
    }
    let stored = |id: JobId| {
        service
            .db
            .get::<Job>(Table::Job, &id.to_string())
            .unwrap()
            .unwrap()
    };
    // A task still in progress is refused, and the whole request with it.
    assert!(matches!(
        service
            .execute(Command::DismissJobs(vec![failed.id, running.id]))
            .await,
        Err(Failure::Validation(_))
    ));
    assert!(!stored(failed.id).dismissed);
    assert!(!stored(running.id).dismissed);
    service
        .execute(Command::DismissJobs(vec![failed.id]))
        .await
        .unwrap();
    assert!(stored(failed.id).dismissed);
    assert_eq!(service.db.jobs_page(0, 200).unwrap().len(), 2);
    // Trying it again brings it back to the list.
    service.execute(Command::Retry(failed.id)).await.unwrap();
    assert!(!stored(failed.id).dismissed);
}
#[tokio::test]
async fn a_media_icon_survives_garbage_collection_and_reaches_new_chapters() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [13; 32]).unwrap();
    let input = root.path().join("audio");
    std::fs::write(&input, b"encrypted source fixture").unwrap();
    let audio = service.store.put(&input, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &audio.id.to_string(), &audio)
        .unwrap();
    let (media, recipe) = catalogue_fixture(&service, audio.id, "Berceuse");
    let Reply::Asset(icon) = service
        .execute(Command::SavePixelArt(Box::new(PixelArt::blank())))
        .await
        .unwrap()
    else {
        panic!("saving pixel art returns its asset");
    };
    service
        .execute(Command::SetMediaIcon {
            media: media.id,
            icon: Some(IconReference::Local { asset: icon }),
        })
        .await
        .unwrap();
    // The picker's short lease is gone: only the media keeps the icon now.
    service
        .db
        .put(
            Table::Remote,
            &format!("draft-asset:{icon}"),
            &DraftAssetLease {
                asset: icon,
                account: None,
                expires: 0,
            },
        )
        .unwrap();
    service.execute(Command::CollectGarbage).await.unwrap();
    assert!(service.asset(icon).is_ok());
    let playlist = Playlist::new("Dodo".into()).unwrap();
    service.db.save_playlist(&playlist).unwrap();
    service
        .execute(Command::AddMedia {
            playlist: playlist.id,
            media: vec![(media.id, recipe.id)],
            part_title: None,
            mark_title: None,
            chapter: None,
        })
        .await
        .unwrap();
    let chapter = &service.playlist(playlist.id).unwrap().chapters[0];
    for reference in std::iter::once(&chapter.icon).chain(chapter.tracks.iter().map(|t| &t.icon)) {
        assert!(matches!(reference, Some(IconReference::Local { asset }) if *asset == icon));
    }
    // An icon missing from the library is refused rather than stored.
    assert!(
        service
            .execute(Command::SetMediaIcon {
                media: media.id,
                icon: Some(IconReference::Local {
                    asset: AssetId::new()
                }),
            })
            .await
            .is_err()
    );
    // Removing it from the media leaves the playlist's copy, which still roots the image.
    service
        .execute(Command::SetMediaIcon {
            media: media.id,
            icon: None,
        })
        .await
        .unwrap();
    service.execute(Command::CollectGarbage).await.unwrap();
    assert!(service.asset(icon).is_ok());
    service
        .execute(Command::DeletePlaylist(playlist.id))
        .await
        .unwrap();
    service.execute(Command::CollectGarbage).await.unwrap();
    assert!(service.asset(icon).is_err());
}
#[tokio::test]
async fn a_yoto_icon_of_another_account_is_not_copied_into_a_playlist() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [14; 32]).unwrap();
    let input = root.path().join("audio");
    std::fs::write(&input, b"encrypted source fixture").unwrap();
    let audio = service.store.put(&input, "mp3").unwrap();
    service
        .db
        .put(Table::Asset, &audio.id.to_string(), &audio)
        .unwrap();
    let owner = AccountId::new("owner").unwrap();
    let other = AccountId::new("other").unwrap();
    let Reply::Asset(local) = service
        .execute(Command::SavePixelArt(Box::new(PixelArt::blank())))
        .await
        .unwrap()
    else {
        panic!("saving pixel art returns its asset");
    };
    let yoto = |account: &AccountId| IconReference::Yoto {
        account: account.clone(),
        media: YotoMediaId::new("icon").unwrap(),
    };
    let same = |a: Option<&IconReference>, b: Option<&IconReference>| {
        serde_json::to_value(a).unwrap() == serde_json::to_value(b).unwrap()
    };
    // Each media goes into its own playlist of the owner's account.
    for (title, icon, kept) in [
        ("Autre compte", yoto(&other), false),
        ("Même compte", yoto(&owner), true),
        ("Image locale", IconReference::Local { asset: local }, true),
    ] {
        let (media, recipe) = catalogue_fixture(&service, audio.id, title);
        service
            .execute(Command::SetMediaIcon {
                media: media.id,
                icon: Some(icon.clone()),
            })
            .await
            .unwrap();
        let mut playlist = Playlist::new(title.into()).unwrap();
        playlist.origin = DraftOrigin::Existing {
            base: RemoteBase {
                account: owner.clone(),
                card: CardId::new("card").unwrap(),
                document: serde_json::json!({}),
            },
        };
        service.db.save_playlist(&playlist).unwrap();
        service
            .execute(Command::AddMedia {
                playlist: playlist.id,
                media: vec![(media.id, recipe.id)],
                part_title: None,
                mark_title: None,
                chapter: None,
            })
            .await
            .unwrap();
        let chapter = &service.playlist(playlist.id).unwrap().chapters[0];
        assert!(!chapter.tracks.is_empty());
        let expected = kept.then_some(&icon);
        assert!(same(chapter.icon.as_ref(), expected), "{title}");
        for track in &chapter.tracks {
            assert!(same(track.icon.as_ref(), expected), "{title}");
        }
        // The media keeps its own icon, whatever the playlist took.
        let stored = service.media(media.id).unwrap().icon;
        assert!(same(stored.as_ref(), Some(&icon)), "{title}");
    }
}
#[tokio::test]
async fn a_cover_preview_is_a_small_png_of_the_cover() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::isolated(root.path().join("profile"), tools(), [15; 32]).unwrap();
    let file = root.path().join("cover.png");
    image::RgbaImage::from_pixel(960, 1520, image::Rgba([200, 40, 90, 255]))
        .save(&file)
        .unwrap();
    let asset = service
        .execute(Command::StoreImage {
            path: file,
            pixel_art: false,
        })
        .await
        .unwrap()
        .into_asset()
        .unwrap();
    let bytes = service
        .execute(Command::CoverPreview(asset))
        .await
        .unwrap()
        .into_picture()
        .unwrap();
    let preview = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
    assert_eq!((preview.width(), preview.height()), (303, 480));
    assert_eq!(preview.to_rgba8().get_pixel(150, 240).0, [200, 40, 90, 255]);
    assert!(
        service
            .execute(Command::CoverPreview(AssetId::new()))
            .await
            .is_err()
    );
}
