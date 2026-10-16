//! A holder running a real program on a real PTY, driven by a client.

use std::time::Duration;

use gc_term::client;
use gc_term::holder::{self, Spec};
use gc_term::protocol::{FromHolder, Kind, ToHolder};
use gc_term::screen::Screen;
use tokio::net::UnixListener;

/// A fresh directory for sockets, short enough for a socket path.
fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("gc-term-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn attach_type_and_see_the_program_end() {
    let dir = dir("attach");
    let spec = Spec {
        name: "sh".into(),
        command: vec![
            "sh".into(),
            "-c".into(),
            r#"printf 'hello\n'; read line; printf 'got %s\n' "$line"; exit 3"#.into(),
        ],
        cwd: dir.clone(),
        cols: 40,
        rows: 10,
        kind: Kind::Pty,
        first: None,
        env: Vec::new(),
    };
    let listener = UnixListener::bind(client::socket(&dir, "sh")).unwrap();
    let held = tokio::spawn(holder::serve(listener, spec));

    let (info, mut link) = client::connect(&dir, "sh").await.unwrap();
    assert_eq!(info.name, "sh");
    assert!(info.pid.is_some());
    link.send(&ToHolder::Attach { cols: 40, rows: 10 })
        .await
        .unwrap();

    // What the client sees, drawn in a terminal of its own.
    let mut seen = Screen::new(40, 10).unwrap();
    let mut typed = false;
    let code = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match link.recv().await.unwrap() {
                Some(FromHolder::Screen(bytes) | FromHolder::Output(bytes)) => {
                    seen.feed(&bytes);
                }
                Some(FromHolder::Exited(code)) => return code,
                Some(FromHolder::Hello(_)) => {}
                None => panic!("the holder left without saying how the program ended"),
            }
            if !typed && seen.text().unwrap().contains("hello") {
                typed = true;
                link.send(&ToHolder::Input(b"abc\r".to_vec()))
                    .await
                    .unwrap();
            }
        }
    })
    .await
    .expect("the program should end");

    assert_eq!(code, 3);
    let text = seen.text().unwrap();
    assert!(text.contains("got abc"), "{text}");
    held.await.unwrap().unwrap();
}

#[tokio::test]
async fn listing_finds_holders_and_clears_dead_sockets() {
    let dir = dir("list");
    let spec = Spec {
        name: "sleeper".into(),
        command: vec!["sleep".into(), "30".into()],
        cwd: dir.clone(),
        cols: 80,
        rows: 24,
        kind: Kind::Pty,
        first: None,
        env: Vec::new(),
    };
    let listener = UnixListener::bind(client::socket(&dir, "sleeper")).unwrap();
    let held = tokio::spawn(holder::serve(listener, spec));
    // A socket left by a holder that died.
    drop(std::os::unix::net::UnixListener::bind(client::socket(&dir, "dead")).unwrap());

    let names: Vec<String> = client::list(&dir)
        .await
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert_eq!(names, ["sleeper"]);
    // A program another test starts at the moment the dead socket is made
    // can inherit it for an instant (macOS has no SOCK_CLOEXEC); once that
    // passes, listing removes it.
    for _ in 0..20 {
        if !client::socket(&dir, "dead").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        client::list(&dir).await;
    }
    assert!(!client::socket(&dir, "dead").exists());

    let (_, mut link) = client::connect(&dir, "sleeper").await.unwrap();
    link.send(&ToHolder::Kill).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), held)
        .await
        .expect("killing should end the holder")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn whoever_types_last_sets_the_size() {
    let dir = dir("latest");
    let spec = Spec {
        name: "size".into(),
        command: vec![
            "sh".into(),
            "-c".into(),
            "while read line; do stty size; done".into(),
        ],
        cwd: dir.clone(),
        cols: 80,
        rows: 24,
        kind: Kind::Pty,
        first: None,
        env: Vec::new(),
    };
    let listener = UnixListener::bind(client::socket(&dir, "size")).unwrap();
    let held = tokio::spawn(holder::serve(listener, spec));
    let (_, mut small) = client::connect(&dir, "size").await.unwrap();
    let (_, mut large) = client::connect(&dir, "size").await.unwrap();
    small
        .send(&ToHolder::Attach { cols: 60, rows: 20 })
        .await
        .unwrap();
    large
        .send(&ToHolder::Attach {
            cols: 100,
            rows: 30,
        })
        .await
        .unwrap();
    // Messages from different clients aren't ordered: wait until the large
    // one has attached before the small one types.
    assert!(matches!(
        large.recv().await.unwrap(),
        Some(FromHolder::Screen(_))
    ));

    /// Reads `link`'s output until it shows `want`.
    async fn until(link: &mut gc_term::protocol::ClientLink<tokio::net::UnixStream>, want: &str) {
        let mut seen = String::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !seen.contains(want) {
                if let Some(FromHolder::Screen(b) | FromHolder::Output(b)) =
                    link.recv().await.unwrap()
                {
                    seen.push_str(&String::from_utf8_lossy(&b));
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never saw {want:?} in {seen:?}"));
    }

    small.send(&ToHolder::Input(b"\r".to_vec())).await.unwrap();
    until(&mut large, "20 60").await;
    large.send(&ToHolder::Input(b"\r".to_vec())).await.unwrap();
    until(&mut large, "30 100").await;

    large.send(&ToHolder::Kill).await.unwrap();
    held.await.unwrap().unwrap();
}

#[tokio::test]
async fn resizing_tells_the_program() {
    let dir = dir("winch");
    let spec = Spec {
        name: "winch".into(),
        command: vec![
            "sh".into(),
            "-c".into(),
            "trap 'echo WINCH $(stty size)' WINCH; echo ready; while :; do sleep 0.05; done".into(),
        ],
        cwd: dir.clone(),
        cols: 80,
        rows: 24,
        kind: Kind::Pty,
        first: None,
        env: Vec::new(),
    };
    let listener = UnixListener::bind(client::socket(&dir, "winch")).unwrap();
    let held = tokio::spawn(holder::serve(listener, spec));
    let (_, mut link) = client::connect(&dir, "winch").await.unwrap();
    link.send(&ToHolder::Attach { cols: 80, rows: 24 })
        .await
        .unwrap();
    let mut seen = String::new();
    let mut resized = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !seen.contains("WINCH 30 100") {
            if let Some(FromHolder::Screen(b) | FromHolder::Output(b)) = link.recv().await.unwrap()
            {
                seen.push_str(&String::from_utf8_lossy(&b));
            }
            if !resized && seen.contains("ready") {
                resized = true;
                link.send(&ToHolder::Resize {
                    cols: 100,
                    rows: 30,
                })
                .await
                .unwrap();
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the program never heard of the resize: {seen:?}"));
    link.send(&ToHolder::Kill).await.unwrap();
    held.await.unwrap().unwrap();
}

#[tokio::test]
async fn full_screen_programs_redraw_when_resized() {
    let dir = dir("vim");
    let spec = Spec {
        name: "vim".into(),
        command: vec![
            "vim".into(),
            "-u".into(),
            "NONE".into(),
            "-c".into(),
            "set laststatus=2".into(),
            "/etc/hosts".into(),
        ],
        cwd: dir.clone(),
        cols: 80,
        rows: 24,
        kind: Kind::Pty,
        first: None,
        env: Vec::new(),
    };
    let listener = UnixListener::bind(client::socket(&dir, "vim")).unwrap();
    let held = tokio::spawn(holder::serve(listener, spec));
    let (_, mut link) = client::connect(&dir, "vim").await.unwrap();
    link.send(&ToHolder::Attach { cols: 80, rows: 24 })
        .await
        .unwrap();

    /// The row vim's status line is on, once it shows.
    async fn status_row(
        link: &mut gc_term::protocol::ClientLink<tokio::net::UnixStream>,
        seen: &mut Screen,
        want: usize,
    ) -> usize {
        fn row(seen: &Screen) -> Option<usize> {
            seen.text()
                .unwrap()
                .lines()
                .position(|l| l.contains("hosts"))
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Some(FromHolder::Screen(b) | FromHolder::Output(b)) =
                    link.recv().await.unwrap()
                {
                    seen.feed(&b);
                }
                if row(seen) == Some(want) {
                    break;
                }
            }
        })
        .await;
        row(seen).unwrap_or(usize::MAX)
    }

    let mut seen = Screen::new(80, 24).unwrap();
    assert_eq!(status_row(&mut link, &mut seen, 22).await, 22);
    link.send(&ToHolder::Resize { cols: 80, rows: 18 })
        .await
        .unwrap();
    let _ = seen.resize(80, 18).unwrap();
    assert_eq!(
        status_row(&mut link, &mut seen, 16).await,
        16,
        "{}",
        seen.text().unwrap()
    );

    link.send(&ToHolder::Kill).await.unwrap();
    held.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_lines_program_keeps_its_log_for_whoever_attaches() {
    let dir = dir("lines");
    let spec = Spec {
        name: "json".into(),
        command: vec![
            "sh".into(),
            "-c".into(),
            r#"read hello; printf '{"hello":"%s"}\n' "$hello"; while read line; do printf '{"echo":%s}\n' "$line"; done"#.into(),
        ],
        cwd: dir.clone(),
        cols: 80,
        rows: 24,
        kind: Kind::Lines,
        first: Some("hi".into()),
        env: Vec::new(),
    };
    let listener = UnixListener::bind(client::socket(&dir, "json")).unwrap();
    let held = tokio::spawn(holder::serve(listener, spec));

    // Wait for the greeting's answer to be in the log, then attach late.
    let log = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (info, mut link) = client::connect(&dir, "json").await.unwrap();
            assert_eq!(info.kind, Kind::Lines);
            link.send(&ToHolder::Attach { cols: 80, rows: 24 })
                .await
                .unwrap();
            if let Some(FromHolder::Screen(log)) = link.recv().await.unwrap()
                && !log.is_empty()
            {
                return (log, link);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let (log, mut link) = log;
    assert_eq!(log, b"{\"hello\":\"hi\"}\n");

    link.send(&ToHolder::Input(b"42\n".to_vec())).await.unwrap();
    let Some(FromHolder::Output(line)) = link.recv().await.unwrap() else {
        panic!("expected a line");
    };
    assert_eq!(line, b"{\"echo\":42}\n");
    link.send(&ToHolder::Kill).await.unwrap();
    held.await.unwrap().unwrap();
}
