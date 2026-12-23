//! Plain text output.

pub struct Table {
    header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub fn new(header: &[&str]) -> Self {
        Table {
            header: header.iter().map(|h| h.to_string()).collect(),
            rows: Vec::new(),
        }
    }

    pub fn to_tsv(&self) -> String {
        std::iter::once(&self.header)
            .chain(&self.rows)
            .map(|r| r.join("\t") + "\n")
            .collect()
    }

    /// Aligned columns; columns that hold only numbers are right-aligned.
    pub fn to_text(&self) -> String {
        let width = |i: usize| {
            self.rows
                .iter()
                .chain([&self.header])
                .map(|r| r[i].chars().count())
                .max()
                .unwrap_or(0)
        };
        let numeric = |i: usize| {
            self.rows.iter().all(|r| {
                r[i].is_empty() || r[i] == "-" || r[i].trim_end_matches('?').parse::<f64>().is_ok()
            })
        };
        let cols: Vec<(usize, bool)> = (0..self.header.len())
            .map(|i| (width(i), numeric(i)))
            .collect();
        let line = |cells: &[String]| {
            let cells: Vec<String> = cells
                .iter()
                .zip(&cols)
                .map(|(c, &(w, right))| {
                    if right {
                        format!("{c:>w$}")
                    } else {
                        format!("{c:<w$}")
                    }
                })
                .collect();
            cells.join("  ").trim_end().to_string() + "\n"
        };
        let rule: Vec<String> = cols.iter().map(|&(w, _)| "-".repeat(w)).collect();
        let mut out = line(&self.header) + &line(&rule);
        for r in &self.rows {
            out += &line(r);
        }
        out
    }
}
