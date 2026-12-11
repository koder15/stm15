mod app;
mod dialog;
mod form;
mod tunnel;
mod ui;

use app::{execute_action, Action, App};
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tunnel::TunnelManager;

fn main() -> anyhow::Result<()> {
    let config_path = std::env::args().nth(1).map(std::path::PathBuf::from);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let _guard = rt.enter();

    let mgr = TunnelManager::new(config_path);
    let manager = Arc::new(Mutex::new(mgr));

    // Start enabled tunnels (now inside runtime context)
    {
        let m = manager.lock().unwrap();
        m.start_all_enabled();
    }

    // Spawn health check loop
    rt.spawn(tunnel::health_check_loop(manager.clone()));

    // Terminal setup
    enable_raw_mode()?;
    std::io::stdout().execute(EnterAlternateScreen)?;
    std::io::stdout().execute(EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;

    let mut app = App::new(manager.clone());

    let result = run_tui(&rt, &mut terminal, &mut app, manager.clone());

    // Cleanup
    disable_raw_mode()?;
    std::io::stdout().execute(DisableMouseCapture)?;
    std::io::stdout().execute(LeaveAlternateScreen)?;

    // Stop all tunnels before exit
    {
        if let Ok(mgr) = manager.lock() {
            mgr.stop_all();
        }
    }

    drop(_guard);
    result
}

fn run_tui(
    rt: &tokio::runtime::Runtime,
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    app: &mut App,
    manager: Arc<Mutex<TunnelManager>>,
) -> anyhow::Result<()> {
    loop {
        // Drain pending actions
        let actions = app.take_actions();
        for action in actions {
            let is_quit = matches!(action, Action::Quit);
            rt.block_on(execute_action(action, manager.clone(), app));
            if is_quit {
                return Ok(());
            }
        }

        // Handle input
        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key)
                    if key.kind == KeyEventKind::Press || key.kind == KeyEventKind::Repeat =>
                {
                    // Ctrl+C ikut ditangani app supaya lewat konfirmasi quit.
                    app.handle_key(key);
                }
                Event::Mouse(mouse) => app.handle_mouse(mouse),
                // Resize ditangani otomatis oleh ratatui pada draw berikutnya;
                // event-nya tetap dibaca supaya tidak menumpuk.
                Event::Resize(_, _) => {}
                _ => {}
            }
        }

        // Redraw
        terminal.draw(|f| app.render(f))?;
    }
}
