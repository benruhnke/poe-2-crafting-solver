//! The solver at work in the background.

use eframe::egui;
use poe_calc::problem::{GameData, Problem, solve};
use poe_calc::solution::{Cache, Solution};
use poe_calc::solve::{Control, Progress};
use poe_calc::tr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

pub struct Job {
    pub problem: Problem,
    control: Arc<Control>,
    started: Instant,
    result: mpsc::Receiver<Result<PathBuf, String>>,
}

impl Job {
    /// Solves the problem and stores the solution in the cache.
    pub fn start(
        data: Arc<GameData>,
        cache: Arc<Cache>,
        problem: Problem,
        memory_gb: f64,
        ctx: egui::Context,
    ) -> Job {
        let control = Arc::new(Control::default());
        let bytes = (memory_gb * 1e9) as usize;
        control.max_bytes.store(bytes, Ordering::Relaxed);
        let (send, result) = mpsc::channel();
        let started = Instant::now();
        let (c, p) = (control.clone(), problem.clone());
        std::thread::spawn(move || {
            let run = || {
                let solved = solve(&data, &p, c.clone())?;
                c.update(|p| p.phase = tr!("progress.simulating").into());
                let solution = Solution::new(&solved, &data, started.elapsed().as_secs_f64())?;
                c.check()?;
                cache.store(&solution, &data)
            };
            let _ = send.send(run());
            ctx.request_repaint();
        });
        Job {
            problem,
            control,
            started,
            result,
        }
    }

    /// The file with the solution, or why there is none; `None` while the solver is running.
    pub fn poll(&self, ctx: &egui::Context) -> Option<Result<PathBuf, String>> {
        match self.result.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(200));
                None
            }
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(tr!("app.solver_stopped").into())),
        }
    }

    pub fn seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn progress(&self) -> Progress {
        self.control.progress.lock().unwrap().clone()
    }

    pub fn cancel(&self) {
        self.control.cancel();
    }
}
