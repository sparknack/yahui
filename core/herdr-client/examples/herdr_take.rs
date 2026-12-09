//! A second Herdr client for checks: takes a tab the way Herdr's own client
//! does when someone works in it (views the tab with `tab.focus`, has the
//! window focus, types), at its own size.
//!
//!   herdr_take CLIENT_SOCKET TAB_ID PANE_ID COLS ROWS
//!
//! Prints `size ROWS COLS` once the pane's frame arrived (the pane's inner
//! size at this client's geometry), then types every line read from stdin
//! into the pane (with Enter) and prints `typed`. At EOF it detaches.
//! Used by GUI checks of hidden views.

use std::io::BufRead;
use std::time::Duration;

use herdr_client::shell::input::type_text;
use herdr_client::{ShellConnection, ShellOptions};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 6 {
        eprintln!("usage: herdr_take CLIENT_SOCKET TAB_ID PANE_ID COLS ROWS");
        std::process::exit(2);
    }
    let (socket, tab, pane) = (args[1].clone(), args[2].clone(), args[3].clone());
    let cols: u16 = args[4].parse().expect("COLS");
    let rows: u16 = args[5].parse().expect("ROWS");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let conn = rt.block_on(async {
        let conn = ShellConnection::connect(
            &socket,
            ShellOptions {
                cols,
                rows,
                ..ShellOptions::default()
            },
        )
        .await
        .expect("connect");
        conn.view_tab(&tab).await.expect("tab.focus");
        conn.focus(true).await.expect("focus");
        conn
    });
    let (lines_tx, mut lines_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(l) => {
                    if lines_tx.send(l).is_err() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    });
    rt.block_on(async {
        let mut reported: Option<(u16, u16)> = None;
        loop {
            if let Some(f) = conn.latest_frame(&pane) {
                if reported != Some((f.rows, f.cols)) {
                    reported = Some((f.rows, f.cols));
                    println!("size {} {}", f.rows, f.cols);
                }
            }
            tokio::select! {
                l = lines_rx.recv() => match l {
                    Some(l) => {
                        conn.send_input(&pane, type_text(&format!("{l}\n")))
                            .await
                            .expect("input");
                        println!("typed");
                    }
                    None => break,
                },
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                _ = conn.closed() => break,
            }
        }
        let _ = conn.detach().await;
    });
}
