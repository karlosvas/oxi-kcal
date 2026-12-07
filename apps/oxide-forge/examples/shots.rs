//! Capturas sin pantalla para revisar la UI: la app real con datos de ejemplo, dibujada con
//! el renderizador por software y guiada por un guion. Deja ficheros PPM en la carpeta.
//!
//! `cargo run -p oxide-forge --example shots -- guion.txt carpeta/`
//!
//! Órdenes (una por línea, `#` comenta): `size W H` · `scale S` · `wait MS` · `click X Y`
//! · `drag X Y DX DY` · `type TEXTO` · `key back|enter` · `shot NOMBRE`.
//! Las coordenadas son lógicas (px de la ventana de 412×915). Con `SHOTS_EMPTY=1` arranca
//! con la base vacía.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{LogicalPosition, PhysicalSize, Rgb8Pixel};

const FRAME: Duration = Duration::from_millis(16);

struct Shots {
    window: Rc<MinimalSoftwareWindow>,
    clock: Cell<Duration>,
    script: String,
    out: PathBuf,
}

impl Platform for Shots {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }

    fn run_event_loop(&self) -> Result<(), slint::PlatformError> {
        let mut scale = 1.0f32;
        for line in self.script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
            let n: Vec<f32> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            match cmd {
                "size" => self.resize(n[0], n[1], scale),
                "scale" => {
                    scale = n[0];
                    self.window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
                }
                "wait" => self.wait(n[0] as u64),
                "click" => self.click(n[0], n[1]),
                "drag" => self.drag(n[0], n[1], n[2], n[3]),
                "type" => {
                    for ch in rest.chars() {
                        self.key(ch.to_string().into());
                    }
                    self.wait(100);
                }
                "key" => {
                    let k = if rest == "enter" { Key::Return } else { Key::Escape };
                    self.key(k.into());
                    self.wait(100);
                }
                "shot" => self.shot(rest),
                _ => eprintln!("orden desconocida: {line}"),
            }
        }
        Ok(())
    }
}

impl Shots {
    fn resize(&self, w: f32, h: f32, scale: f32) {
        self.window.set_size(PhysicalSize::new((w * scale) as u32, (h * scale) as u32));
        self.wait(50);
    }

    fn wait(&self, ms: u64) {
        let end = self.clock.get() + Duration::from_millis(ms);
        while self.clock.get() < end {
            self.clock.set(self.clock.get() + FRAME);
            slint::platform::update_timers_and_animations();
        }
    }

    fn pointer(&self, event: WindowEvent) {
        self.window.dispatch_event(event);
        slint::platform::update_timers_and_animations();
    }

    fn click(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        self.pointer(WindowEvent::PointerMoved { position });
        self.pointer(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
        self.wait(80);
        self.pointer(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        self.wait(120);
    }

    fn drag(&self, x: f32, y: f32, dx: f32, dy: f32) {
        let at = |t: f32| LogicalPosition::new(x + dx * t, y + dy * t);
        self.pointer(WindowEvent::PointerMoved { position: at(0.0) });
        self.pointer(WindowEvent::PointerPressed { position: at(0.0), button: PointerEventButton::Left });
        for i in 1..=12 {
            self.wait(16);
            self.pointer(WindowEvent::PointerMoved { position: at(i as f32 / 12.0) });
        }
        self.pointer(WindowEvent::PointerReleased { position: at(1.0), button: PointerEventButton::Left });
        self.wait(120);
    }

    fn key(&self, text: slint::SharedString) {
        self.window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.window.dispatch_event(WindowEvent::KeyReleased { text });
        slint::platform::update_timers_and_animations();
    }

    fn shot(&self, name: &str) {
        let size = self.window.size();
        let (w, h) = (size.width as usize, size.height as usize);
        let mut buffer = vec![Rgb8Pixel::default(); w * h];
        self.window.request_redraw();
        self.window.draw_if_needed(|r| {
            r.render(&mut buffer, w);
        });
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        ppm.extend(buffer.iter().flat_map(|p| [p.r, p.g, p.b]));
        let path = self.out.join(format!("{name}.ppm"));
        std::fs::write(&path, ppm).expect("no se pudo escribir la captura");
        eprintln!("captura: {}", path.display());
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let script = std::fs::read_to_string(args.next().ok_or("falta el guion")?)?;
    let out = PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&out)?;

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new(412, 915));
    slint::platform::set_platform(Box::new(Shots { window, clock: Cell::new(Duration::ZERO), script, out }))
        .map_err(|e| format!("{e:?}"))?;

    // `SHOTS_EMPTY=1`: base vacía (primer arranque) en vez de los datos de ejemplo.
    let store = if std::env::var_os("SHOTS_EMPTY").is_some() {
        oxide_forge::Store::open_in_memory()?
    } else {
        oxide_forge::open_store(&std::env::temp_dir(), true)?
    };
    oxide_forge::run(store)?;
    Ok(())
}
