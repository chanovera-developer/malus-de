//! Fundido corto con la curva de los controles de macOS Tahoe: arranca suave, va casi recto y se
//! posa sin rebote. Si cambia de destino a medias, sigue desde donde está.

/// Un valor que va de donde esté a su destino en `secs` segundos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tween {
    from: f64,
    to: f64,
    /// Parte del tiempo ya pasada (`1` = quieto).
    at: f64,
    secs: f64,
}

impl Tween {
    pub const fn new(value: f64, secs: f64) -> Self {
        Self { from: value, to: value, at: 1.0, secs }
    }

    pub fn value(&self) -> f64 {
        self.from + (self.to - self.from) * curve(self.at)
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    pub fn is_settled(&self) -> bool {
        self.at >= 1.0
    }

    /// Cambia el destino. Repetir el que ya tiene no reinicia nada.
    pub fn aim(&mut self, to: f64) {
        if to != self.to {
            (self.from, self.to, self.at) = (self.value(), to, 0.0);
        }
    }

    /// Termina ya.
    pub fn settle(&mut self) {
        self.at = 1.0;
    }

    /// Avanza `dt` segundos.
    pub fn step(&mut self, dt: f64) {
        self.at = (self.at + dt.max(0.0) / self.secs).min(1.0);
    }
}

/// Ajustada a la aparición del tirador y de la flecha de las tarjetas (error medio: 0,01).
fn curve(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    (1.0 - (1.0 - t) * (1.0 - t)).powf(1.35)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_follows_the_recording() {
        let mut t = Tween::new(0.0, 0.3);
        t.aim(1.0);
        for (ms, seen) in [(33.0, 0.12), (67.0, 0.28), (100.0, 0.45), (133.0, 0.61), (200.0, 0.84), (267.0, 0.97)] {
            let mut now = t;
            now.step(ms / 1000.0);
            assert!((now.value() - seen).abs() < 0.02, "{ms} ms: {}", now.value());
        }
    }

    #[test]
    fn changing_its_mind_starts_from_where_it_is() {
        let mut t = Tween::new(0.0, 0.3);
        t.aim(1.0);
        t.step(0.12);
        let half = t.value();
        t.aim(0.0);
        assert_eq!(t.value(), half);
        t.step(0.15);
        assert!(t.value() < half && !t.is_settled());
        t.step(0.15);
        assert!(t.is_settled() && t.value() == 0.0);
    }
}
