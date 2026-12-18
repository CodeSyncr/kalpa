//! kalpa-calculator, Calculator: basic and scientific keypads with a running
//! answer, and a tape of past sums (kept in ~/.local/share/kalpa).

use kalpa_shell::{
    calc::{self, Angle},
    store, CalcKey, CalcRow, CalculatorWindow, TapeLine,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{cell::RefCell, rc::Rc};

const BASIC: &[&[(&str, &str, i32)]] = &[
    &[("AC", "clear", 4), ("±", "negate", 2), ("%", "%", 1), ("÷", "÷", 1)],
    &[("7", "7", 0), ("8", "8", 0), ("9", "9", 0), ("×", "×", 1)],
    &[("4", "4", 0), ("5", "5", 0), ("6", "6", 0), ("−", "−", 1)],
    &[("1", "1", 0), ("2", "2", 0), ("3", "3", 0), ("+", "+", 1)],
    &[("0", "0", 0), (".", ".", 0), ("⌫", "back", 2), ("=", "=", 3)],
];

const SCIENCE: &[&[(&str, &str, i32)]] = &[
    &[("(", "(", 2), (")", ")", 2), ("x²", "²", 2), ("xʸ", "^", 2)],
    &[("sin", "sin(", 2), ("cos", "cos(", 2), ("tan", "tan(", 2), ("Deg", "angle", 2)],
    &[("ln", "ln(", 2), ("log", "log(", 2), ("√", "√(", 2), ("x!", "!", 2)],
    &[("π", "π", 2), ("e", "e", 2), ("1/x", "inverse", 2), ("Ans", "ans", 2)],
    &[("sin⁻¹", "asin(", 2), ("cos⁻¹", "acos(", 2), ("tan⁻¹", "atan(", 2), ("eˣ", "exp(", 2)],
];

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    tape: Vec<(String, String)>,
    scientific: bool,
    radians: bool,
}

struct State {
    sum: String,
    answer: String,
    last: String,
    fresh: bool,
    error: bool,
    angle: Angle,
    tape: Vec<(String, String)>,
}

fn rows(src: &[&[(&str, &str, i32)]]) -> ModelRc<CalcRow> {
    ModelRc::new(VecModel::from(
        src.iter()
            .map(|r| CalcRow {
                keys: ModelRc::new(VecModel::from(
                    r.iter().map(|(l, id, k)| CalcKey { label: (*l).into(), id: (*id).into(), kind: *k }).collect::<Vec<_>>(),
                )),
            })
            .collect::<Vec<_>>(),
    ))
}

fn is_op(c: char) -> bool {
    matches!(c, '+' | '−' | '×' | '÷' | '^')
}

impl State {
    fn press(&mut self, id: &str) {
        self.error = false;
        match id {
            "clear" => {
                self.sum.clear();
                self.answer = "0".into();
                self.fresh = false;
            }
            "back" => {
                if self.fresh {
                    self.sum.clear();
                    self.fresh = false;
                } else {
                    // A whole function name goes at once: "sin(" not "sin".
                    let trimmed = self.sum.trim_end_matches(|c: char| c == '(');
                    let cut = trimmed.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                    if cut.len() < trimmed.len() && self.sum.ends_with('(') {
                        self.sum.truncate(cut.len());
                    } else {
                        self.sum.pop();
                    }
                }
            }
            "=" => self.equals(),
            "angle" => {
                self.angle = if self.angle == Angle::Degrees { Angle::Radians } else { Angle::Degrees };
            }
            "negate" => self.negate(),
            "inverse" => {
                let base = if self.fresh || self.sum.is_empty() { self.last.clone() } else { self.sum.clone() };
                self.sum = format!("1÷({base})");
                self.fresh = false;
            }
            "ans" => self.append(&self.last.clone()),
            id => {
                let first = id.chars().next().unwrap_or(' ');
                // After "=", an operator carries on from the answer; anything
                // else starts a new sum.
                if self.fresh {
                    if is_op(first) || matches!(first, '%' | '²' | '!') {
                        self.sum = self.last.clone();
                    } else {
                        self.sum.clear();
                    }
                    self.fresh = false;
                }
                if is_op(first) {
                    // Two operators in a row: the new one replaces the old,
                    // except a minus sign after × ÷ ^ (a negative number).
                    if let Some(prev) = self.sum.chars().last() {
                        if is_op(prev) && !(first == '−' && matches!(prev, '×' | '÷' | '^')) {
                            self.sum.pop();
                        }
                    } else if first != '−' {
                        self.sum = "0".into();
                    }
                }
                self.sum.push_str(id);
            }
        }
        if !self.fresh {
            self.answer = match calc::eval(&self.sum, self.angle) {
                Ok(v) if !self.sum.is_empty() => calc::format(v),
                _ if self.sum.is_empty() => "0".into(),
                _ => self.answer.clone(),
            };
        }
    }

    fn append(&mut self, s: &str) {
        if self.fresh {
            self.sum.clear();
            self.fresh = false;
        }
        self.sum.push_str(s);
    }

    /// ± flips the sign of the last number.
    fn negate(&mut self) {
        if self.fresh {
            self.sum = self.last.clone();
            self.fresh = false;
        }
        let digits = self.sum.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').len();
        let (head, num) = self.sum.split_at(digits);
        if num.is_empty() {
            return;
        }
        let neg = head.ends_with('−') && head[..head.len() - '−'.len_utf8()].chars().last().is_none_or(|c| is_op(c) || c == '(');
        self.sum = if neg { format!("{}{num}", &head[..head.len() - '−'.len_utf8()]) } else { format!("{head}−{num}") };
    }

    fn equals(&mut self) {
        if self.sum.is_empty() || self.fresh {
            return;
        }
        match calc::eval(&self.sum, self.angle) {
            Ok(v) => {
                let a = calc::format(v);
                self.tape.insert(0, (self.sum.clone(), a.clone()));
                self.tape.truncate(100);
                self.last = a.clone();
                self.answer = a;
                self.fresh = true;
            }
            Err(e) => {
                self.answer = e.to_string();
                self.error = true;
            }
        }
    }
}

fn show(ui: &CalculatorWindow, st: &State) {
    ui.set_sum(SharedString::from(if st.fresh { format!("{} =", st.tape.first().map(|t| t.0.as_str()).unwrap_or("")) } else { st.sum.clone() }));
    ui.set_answer(st.answer.clone().into());
    ui.set_error(st.error);
    ui.set_preview(SharedString::new());
    ui.set_angle(if st.angle == Angle::Degrees { "DEG" } else { "RAD" }.into());
    ui.set_tape(ModelRc::new(VecModel::from(
        st.tape.iter().map(|(s, a)| TapeLine { sum: s.into(), answer: a.into() }).collect::<Vec<_>>(),
    )));
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-calculator {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-calculator: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = CalculatorWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.calculator")?;
    let path = store::data_dir().join("calculator.json");
    let saved: Saved = store::load(&path);
    ui.set_basic(rows(BASIC));
    ui.set_science(rows(SCIENCE));
    ui.set_mode(saved.scientific as i32);
    let st = Rc::new(RefCell::new(State {
        sum: String::new(),
        answer: "0".into(),
        last: "0".into(),
        fresh: false,
        error: false,
        angle: if saved.radians { Angle::Radians } else { Angle::Degrees },
        tape: saved.tape,
    }));
    show(&ui, &st.borrow());

    let save = {
        let st = st.clone();
        let h = ui.as_weak();
        move || {
            let s = st.borrow();
            let scientific = h.upgrade().is_some_and(|u| u.get_mode() == 1);
            let _ = store::save(&path, &Saved { tape: s.tape.clone(), scientific, radians: s.angle == Angle::Radians });
        }
    };
    let save = Rc::new(save);

    {
        let (st, h, save) = (st.clone(), ui.as_weak(), save.clone());
        ui.on_key(move |id| {
            let mut s = st.borrow_mut();
            s.press(&id);
            if let Some(u) = h.upgrade() {
                show(&u, &s);
            }
            if id == "=" || id == "angle" {
                drop(s);
                save();
            }
        });
    }
    {
        let h = ui.as_weak();
        ui.on_typed(move |text| {
            let id = match text.as_str() {
                "\n" | "\r" | "=" => "=".to_string(),
                "\u{8}" | "\u{7f}" => "back".into(),
                "\u{1b}" => "clear".into(),
                "*" | "x" | "X" => "×".into(),
                "/" => "÷".into(),
                "-" => "−".into(),
                t if t.chars().all(|c| c.is_ascii_digit() || "+.%^()!πe".contains(c)) && !t.is_empty() => t.to_string(),
                "s" => "sin(".into(),
                "c" => "cos(".into(),
                "t" => "tan(".into(),
                "l" => "ln(".into(),
                "r" => "√(".into(),
                "p" => "π".into(),
                _ => return,
            };
            if let Some(u) = h.upgrade() {
                u.invoke_key(id.into());
            }
        });
    }
    {
        let (st, h) = (st.clone(), ui.as_weak());
        ui.on_recall(move |i| {
            let mut s = st.borrow_mut();
            if let Some((_, a)) = s.tape.get(i as usize).cloned() {
                s.append(&a);
                s.press("");
            }
            if let Some(u) = h.upgrade() {
                show(&u, &s);
            }
        });
    }
    {
        let (st, h, save) = (st.clone(), ui.as_weak(), save.clone());
        ui.on_clear_tape(move || {
            st.borrow_mut().tape.clear();
            if let Some(u) = h.upgrade() {
                show(&u, &st.borrow());
            }
            save();
        });
    }
    kalpa_shell::wire_chrome!(ui);
    {
        let save = save.clone();
        ui.on_win_close(move || {
            save();
            let _ = slint::quit_event_loop();
        });
    }
    ui.run()?;
    save();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> State {
        State { sum: String::new(), answer: "0".into(), last: "0".into(), fresh: false, error: false, angle: Angle::Degrees, tape: vec![] }
    }

    #[test]
    fn keys_make_sums() {
        let mut s = st();
        for k in ["1", "2", "×", "7", "+", "3", "="] {
            s.press(k);
        }
        assert_eq!(s.answer, "87");
        // An operator after "=" carries on from the answer.
        for k in ["−", "7", "="] {
            s.press(k);
        }
        assert_eq!(s.answer, "80");
        // A digit after "=" starts again.
        for k in ["5", "="] {
            s.press(k);
        }
        assert_eq!(s.answer, "5");
    }

    #[test]
    fn operators_replace_each_other() {
        let mut s = st();
        for k in ["8", "+", "×", "2", "="] {
            s.press(k);
        }
        assert_eq!(s.answer, "16");
        let mut s = st();
        for k in ["8", "×", "−", "2", "="] {
            s.press(k);
        }
        assert_eq!(s.answer, "-16");
    }

    #[test]
    fn negate_and_back() {
        let mut s = st();
        for k in ["1", "2", "negate"] {
            s.press(k);
        }
        assert_eq!(s.sum, "−12");
        s.press("negate");
        assert_eq!(s.sum, "12");
        let mut s = st();
        for k in ["sin(", "back"] {
            s.press(k);
        }
        assert_eq!(s.sum, "");
    }
}
