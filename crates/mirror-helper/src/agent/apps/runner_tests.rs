//! An agent may not take away the program that reads the screen for it, whoever signed that one: docs/runner.md tells
//! everybody to take a prefix of their own.

use std::path::PathBuf;

use mirror_input::SimPhone;

use super::*;

/// The app that the Runner is started for, and the Runner. Xcode gives them these names.
const HOST: &str = "AgentMobileRunner";
const RUNNER: &str = "AgentMobileRunnerUITests-Runner";
const PARTS: [(&str, &str); 3] = [
    (HOST, "com.example.myname.runner"),
    (RUNNER, "com.example.myname.runner.tests.xctrunner"),
    // Some tools for signing put the team behind it.
    (
        RUNNER,
        "com.example.myname.runner.tests.xctrunner.ABCDE12345",
    ),
];

struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let name = format!("agent-mobile-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn package(&self, name: &str, id: &str) -> PathBuf {
        let file = self.0.join(format!("{id}.ipa"));
        std::fs::write(&file, format!("name={name}\nid={id}\n")).unwrap();
        file
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn iphone() -> SimPhone {
    SimPhone::new("".parse().unwrap())
}

async fn inspect(args: Value, phone: &SimPhone) -> Outcome {
    package::inspect(tools::read(args).unwrap(), phone).await
}

fn assert_kept(outcome: Outcome, what: &str) {
    let refused = outcome.err().unwrap_or_else(|| panic!("{what} is allowed"));
    assert_eq!(refused.code, "INVALID_ARGUMENT", "{what}");
    assert!(refused.message.contains("Runner of AgentMobile"), "{what}");
}

#[tokio::test]
async fn a_runner_with_any_prefix_is_neither_stopped_nor_removed() {
    let folder = Folder::new("runner-kept");
    for (name, id) in PARTS {
        let phone = iphone();
        phone.install(&folder.package(name, id)).await.unwrap();
        for wanted in [name, id] {
            let stopped = pick::find_to_end(&phone, wanted).await;
            assert_kept(stopped.map(|app| done(&app)), &format!("stopping {wanted}"));
            let asked = inspect(json!({"name": wanted}), &phone).await;
            assert_kept(asked, &format!("asking to remove {wanted}"));
        }
        let removed = run_agreed(
            "uninstall_app".into(),
            json!({"id": id}),
            Arc::new(phone.clone()),
        );
        assert_kept(removed.await, &format!("removing {id}"));
        assert!(phone.find(id).await.unwrap().is_some());
        // It is no secret, and may be opened.
        assert_eq!(pick::find(&phone, name).await.unwrap().id, id);
    }
}

#[tokio::test]
async fn nothing_takes_the_place_of_a_runner_with_any_prefix() {
    let folder = Folder::new("runner-place");
    for (name, id) in PARTS {
        // With its own name, whether it is there or not. Under another name it still takes the place of the one there.
        for (is_there, called) in [(false, name), (true, name), (true, "Basil")] {
            let phone = iphone();
            if is_there {
                phone.install(&folder.package(name, id)).await.unwrap();
            }
            let what = format!("{called} as {id}");
            let args = json!({"path": folder.package(called, id)});
            assert_kept(inspect(args.clone(), &phone).await, &what);
            let installed = run_agreed("install_app".into(), args, Arc::new(phone)).await;
            assert_kept(installed, &what);
        }
    }
}

#[tokio::test]
async fn apps_that_only_sound_like_the_runner_are_like_any_other() {
    let folder = Folder::new("runner-others");
    for (name, id) in [
        ("Runner", "com.example.runner"),
        // The tests of somebody else's app.
        ("RunnerUITests-Runner", "com.example.runner.tests.xctrunner"),
        ("AgentMobileRunner", "com.example.marathon"),
        ("AgentMobile", "com.example.agentmobile"),
    ] {
        let phone = iphone();
        let args = json!({"path": folder.package(name, id)});
        inspect(args.clone(), &phone).await.unwrap();
        let shared: Arc<dyn Apps> = Arc::new(phone.clone());
        run_agreed("install_app".into(), args, shared.clone())
            .await
            .unwrap();
        assert_eq!(pick::find_to_end(&phone, name).await.unwrap().id, id);
        run_agreed("uninstall_app".into(), json!({"id": id}), shared)
            .await
            .unwrap();
    }
}

fn done(app: &AppInfo) -> Done {
    Done {
        ok: Value::Null,
        text: app.id.clone(),
    }
}
