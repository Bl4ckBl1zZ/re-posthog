//! The text of a message, in the form that each channel needs.

use app_destinations::templates::{self, markdown_escape, slack_escape};
use serde_json::{Value, json};

/// Of Discord. Slack and Teams take more.
const DISCORD: usize = 2000;
const CHAT: usize = 19_000;

#[derive(Debug, Default, Clone)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Default, Clone)]
pub struct Section {
    pub title: String,
    pub link: String,
    /// Why the numbers can be wrong.
    pub warning: Option<String>,
    pub table: Option<Table>,
    pub note: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Notice {
    pub subject: String,
    pub lines: Vec<String>,
    pub sections: Vec<Section>,
    /// Text and address of the main link.
    pub link: (String, String),
    /// Only in e-mails.
    pub footer: Option<(String, String)>,
    /// What a webhook gets.
    pub data: Value,
}

fn html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

pub(crate) fn cut(text: String, max: usize) -> String {
    if text.chars().count() <= max {
        return text;
    }
    text.chars().take(max).chain(['…']).collect()
}

impl Table {
    /// Columns below each other, for fonts where all letters are as wide.
    fn text(&self) -> String {
        let cell = |text: &str| cut(text.replace(['\n', '\r', '`'], " "), 40);
        let mut lines = vec![
            self.headers
                .iter()
                .map(|text| cell(text))
                .collect::<Vec<_>>(),
        ];
        let rows = self.rows.iter();
        lines.extend(rows.map(|row| row.iter().map(|text| cell(text)).collect()));
        let width = |column: usize| {
            let cells = lines.iter().filter_map(|line| line.get(column));
            cells.map(|cell| cell.chars().count()).max().unwrap_or(0)
        };
        let widths: Vec<_> = (0..self.headers.len()).map(width).collect();
        let line = |line: &Vec<String>| {
            let cells = line.iter().zip(&widths);
            let cells = cells.map(|(cell, &width)| format!("{cell:<width$}"));
            cells.collect::<Vec<_>>().join("  ").trim_end().to_owned()
        };
        lines.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    fn html(&self) -> String {
        const CELL: &str = "padding:4px 10px;border-bottom:1px solid #ddd;text-align:left";
        let row = |tag: &str, cells: &[String]| {
            let cells = cells
                .iter()
                .map(|cell| format!("<{tag} style=\"{CELL}\">{}</{tag}>", html(cell)));
            format!("<tr>{}</tr>", cells.collect::<String>())
        };
        let rows: String = self.rows.iter().map(|cells| row("td", cells)).collect();
        format!(
            "<table style=\"border-collapse:collapse;font-size:13px\">{}{rows}</table>",
            row("th", &self.headers)
        )
    }
}

impl Notice {
    fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        for section in &self.sections {
            text += &format!("\n\n{}\n{}\n", section.title, section.link);
            if let Some(warning) = &section.warning {
                text += &format!("{warning}\n");
            }
            if let Some(table) = &section.table {
                text += &format!("\n{}\n", table.text());
            }
            if let Some(note) = &section.note {
                text += &format!("{note}\n");
            }
        }
        let (label, link) = &self.link;
        text += &format!("\n\n{label}: {link}\n");
        if let Some((label, link)) = &self.footer {
            text += &format!("\n--\n{label}: {link}\n");
        }
        text
    }

    fn html(&self) -> String {
        let lines = self.lines.iter();
        let mut body: String = lines.map(|line| format!("<p>{}</p>", html(line))).collect();
        for section in &self.sections {
            let (title, link) = (html(&section.title), html(&section.link));
            body += &format!("<h2 style=\"font-size:16px\"><a href=\"{link}\">{title}</a></h2>");
            if let Some(warning) = &section.warning {
                body += &format!("<p><strong>{}</strong></p>", html(warning));
            }
            if let Some(table) = &section.table {
                body += &table.html();
            }
            if let Some(note) = &section.note {
                body += &format!("<p style=\"color:#666\">{}</p>", html(note));
            }
        }
        let (label, link) = (html(&self.link.0), html(&self.link.1));
        body += &format!("<p><a href=\"{link}\">{label}</a></p>");
        if let Some((label, link)) = &self.footer {
            let (label, link) = (html(label), html(link));
            body += &format!("<p style=\"font-size:12px\"><a href=\"{link}\">{label}</a></p>");
        }
        format!("<div style=\"font-family:sans-serif;font-size:14px\">{body}</div>")
    }

    /// For chats, which write bold text and links in their own ways.
    fn chat(
        &self,
        bold: &str,
        escape: fn(&str) -> String,
        link: fn(&str, &str) -> String,
        max: usize,
    ) -> String {
        let mut text = format!("{bold}{}{bold}", escape(&self.subject));
        let end = format!("\n\n{}", link(&self.link.0, &self.link.1));
        let room = max.saturating_sub(end.chars().count() + 1);
        for line in &self.lines {
            text += &format!("\n\n{}", escape(line));
        }
        for section in &self.sections {
            let mut title = format!("\n\n{}", link(&section.title, &section.link));
            if let Some(warning) = &section.warning {
                title += &format!("\n\n{}", escape(warning));
            }
            let mut part = title.clone();
            if let Some(note) = &section.note {
                part += &format!("\n\n{}", escape(note));
            }
            if let Some(table) = &section.table {
                // Slack reads its three characters in code as well.
                let table = match bold {
                    "*" => slack_escape(&table.text()),
                    _ => table.text(),
                };
                part += &format!("\n```\n{table}\n```");
            }
            // A table that is cut in the middle would not close.
            if text.chars().count() + part.chars().count() > room {
                part = title;
            }
            if text.chars().count() + part.chars().count() > room {
                break;
            }
            text += &part;
        }
        cut(text, room) + end.as_str()
    }

    pub fn body(&self, channel: &str) -> Value {
        match channel {
            "email" => json!({"text": self.text(), "html": self.html()}),
            "slack" => {
                let link = |label: &str, url: &str| {
                    let label = slack_escape(label).replace('|', "/");
                    format!("<{}|{label}>", slack_escape(url))
                };
                let mut body = templates::slack(&self.chat("*", slack_escape, link, CHAT), None);
                body["unfurl_links"] = json!(false);
                body
            }
            "discord" => {
                let link = |label: &str, url: &str| format!("{}: {url}", markdown_escape(label));
                templates::discord(&self.chat("**", markdown_escape, link, DISCORD))
            }
            "teams" => {
                let link = |label: &str, url: &str| format!("[{}]({url})", markdown_escape(label));
                templates::teams(&self.chat("**", markdown_escape, link, CHAT))
            }
            _ => self.data.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice() -> Notice {
        let table = Table {
            headers: vec!["Browser".into(), "Views".into()],
            rows: vec![
                vec!["<b>Chrome</b>".into(), "12".into()],
                vec!["X".into(), "3".into()],
            ],
        };
        Notice {
            subject: "Views & more <!channel>".into(),
            lines: vec!["Hello".into()],
            sections: vec![Section {
                title: "Views".into(),
                link: "https://a.example/1?a=1&b=2".into(),
                table: Some(table),
                note: None,
                warning: None,
            }],
            link: ("Open".into(), "https://a.example".into()),
            footer: Some(("Unsubscribe".into(), "https://a.example/u".into())),
            data: json!({"a": 1}),
        }
    }

    #[test]
    fn names_from_the_data_cannot_break_out() {
        let mail = notice().body("email");
        let html = mail["html"].as_str().unwrap();
        assert!(html.contains("&lt;b&gt;Chrome&lt;/b&gt;") && !html.contains("<b>Chrome"));
        assert!(html.contains("href=\"https://a.example/1?a=1&amp;b=2\""));
        let text = mail["text"].as_str().unwrap();
        assert!(text.contains("Browser        Views\n<b>Chrome</b>  12\nX              3"));
        assert!(text.contains("Unsubscribe: https://a.example/u"));
        let slack = notice().body("slack");
        let slack = slack["text"].as_str().unwrap();
        assert!(
            slack.starts_with("*Views &amp; more &lt;!channel&gt;*\n\nHello"),
            "{slack}"
        );
        assert!(slack.contains("<https://a.example|Open>") && !slack.contains("Unsubscribe"));
        assert_eq!(notice().body("webhook"), json!({"a": 1}));
    }

    #[test]
    fn long_messages_are_cut() {
        let mut long = notice();
        let section = long.sections[0].clone();
        long.sections = vec![section; 100];
        long.lines = vec!["é".repeat(1000)];
        let text = long.body("discord")["content"].as_str().unwrap().to_owned();
        assert!(text.chars().count() <= 2000);
        assert!(text.ends_with("Open: https://a.example"));
    }
}
