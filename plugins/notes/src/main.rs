//! winrust-notes: small notes with pictures and links. A note is one `.note.html` file that any browser opens.
//!   winrust-notes.exe                the notes window
//!   winrust-notes.exe <file>         that note
//!   winrust-notes.exe --new <dir>    a new note, saved into that folder
//!   winrust-notes.exe --serve        the page for the phone (started by the window's phone button)
//!   winrust-notes.exe --remind       shows the reminders that are due (started by the Task Scheduler)
//! One window for all: a second start hands its request to the first. Closed = no process stays, except `--serve`.
#![windows_subsystem = "windows"]
#[macro_use]
extern crate winrust_common;

mod ask;
mod clip;
mod html;
mod model;
mod phone;
mod remind;
mod rich;
mod rtf;
mod store;
mod tasks;
mod tidy;
mod web;
mod win;

pub fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("--serve") => web::serve(),
        Some("--remind") => remind::run(),
        Some("--new") => win::run(win::Ask::New(a.get(1).map(Into::into))),
        Some(p) => win::run(win::Ask::Open(p.into())),
        None => win::run(win::Ask::Show),
    }
}
