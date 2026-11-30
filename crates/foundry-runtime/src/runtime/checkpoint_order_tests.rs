use super::*;
use foundry_core::checkpoint;
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, path::Path, process::Command, sync::mpsc};

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    String::from_utf8(output.stdout).unwrap()
}

// The global checkpoint store is set once per process; nextest runs each test
// in its own process.
#[test]
fn the_composer_is_accepted_before_the_checkpoint_baseline_and_the_baseline_precedes_the_provider()
{
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("file.txt"), "before\n").unwrap();
    git(&repo, &["add", "file.txt"]);
    git(&repo, &["commit", "-qm", "initial"]);
    checkpoint::init(root.path().join("checkpoints"));
    let checkpoints = checkpoint::store().unwrap();

    let store: Database = Arc::new(Mutex::new(
        Store::open_space(&root.path().join("sessions.db")).unwrap(),
    ));
    let cwd = repo.to_str().unwrap().to_owned();
    let summary = locked(&store).unwrap().create("codex", &cwd).unwrap();
    let origin = {
        let store = locked(&store).unwrap();
        let draft = json!({"cwd": cwd, "text": "Edit the file", "selectionStart": 13,
            "selectionEnd": 13, "attachments": [], "mcpTags": []});
        let revision = store.save_composer_draft(summary.id, 0, &draft).unwrap();
        store.composer_origin(summary.id, revision).unwrap()
    };
    // The provider edits the checkout as soon as it receives the turn.
    let binary = root.path().join("mock-provider");
    std::fs::write(&binary, format!(r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    value=json.loads(line)
    method=value.get('method')
    if method=='initialize':
        print(json.dumps({{'id':value['id'],'result':{{}}}}),flush=True)
    elif method in ('thread/start','thread/resume'):
        print(json.dumps({{'id':value['id'],'result':{{'thread':{{'id':'thread'}}}}}}),flush=True)
    elif method=='turn/start':
        open({file:?},'w').write('after\n')
        print(json.dumps({{'id':value['id'],'result':{{'turn':{{'id':'turn'}}}}}}),flush=True)
        print(json.dumps({{'method':'turn/completed','params':{{'turn':{{'status':'completed'}}}}}}),flush=True)
        break
"#, file = repo.join("file.txt").to_str().unwrap())).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Hold the capture gate that every session's checkpoint shares.
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        checkpoints.exclusive(|_| {
            held_tx.send(()).unwrap();
            let _ = release_rx.recv();
            Ok(())
        })
    });
    held_rx.recv().unwrap();

    let (tx, rx) = async_channel::unbounded();
    let (_control, controls) = mpsc::channel();
    let turn_store = store.clone();
    let worker = std::thread::spawn(move || {
        run_turn_using(
            TurnInput {
                composer_origin: Some(origin),
                summary,
                prompt: "Edit the file".into(),
                settings: Settings::default(),
            },
            controls,
            turn_store,
            Arc::new(AtomicBool::new(false)),
            tx,
            |_| Some(binary),
        )
    });

    // Moving the user's text into the transcript must not wait on a capture.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let accepted = loop {
        match rx.try_recv() {
            Ok(update) if matches!(update.transition, TurnTransition::AcceptedComposer(_)) => {
                break true;
            }
            Ok(update) => assert!(!update.finished(), "turn ended early: {}", update.status),
            Err(_) if std::time::Instant::now() >= deadline => break false,
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    release_tx.send(()).unwrap();
    holder.join().unwrap().unwrap();
    worker.join().unwrap();
    assert!(accepted, "the composer waited for the checkpoint gate");

    // The baseline still captured the checkout before the provider edited it.
    let refs = git(
        &repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/foundry/checkpoints",
        ],
    );
    let before = refs.lines().find(|name| name.ends_with("/before")).unwrap();
    assert_eq!(
        git(&repo, &["show", &format!("{before}:file.txt")]),
        "before\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("file.txt")).unwrap(),
        "after\n"
    );
}
