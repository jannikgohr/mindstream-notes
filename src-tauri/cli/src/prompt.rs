//! What only the person at the terminal knows.

use std::io::{self, BufRead, IsTerminal, Read, Write};

use mindstream_host::error::{AppError, AppResult};

/// Whether there is somebody to ask.
pub fn possible() -> bool {
    io::stdin().is_terminal()
}

pub fn line(question: &str) -> AppResult<String> {
    eprint!("{question}");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;
    Ok(answer.trim_end_matches(['\r', '\n']).to_string())
}

/// All of standard input.
pub fn everything() -> AppResult<String> {
    let mut text = String::new();
    io::stdin().lock().read_to_string(&mut text)?;
    Ok(text)
}

/// From the terminal without showing it, or the first line of standard input.
pub fn password(question: &str) -> AppResult<String> {
    let password = if possible() {
        rpassword::prompt_password(question)?
    } else {
        line("")?
    };
    if password.is_empty() {
        return Err(AppError::InvalidArg("a password is required".into()));
    }
    Ok(password)
}

pub fn new_password() -> AppResult<String> {
    let first = password("New password: ")?;
    if possible() && password("The same again: ")? != first {
        return Err(AppError::InvalidArg("the two passwords differ".into()));
    }
    Ok(first)
}

pub fn confirm(question: &str) -> AppResult<()> {
    if !possible() {
        return Err(AppError::InvalidArg(
            "nobody is there to ask; pass --yes to go on".into(),
        ));
    }
    let answer = line(&format!("{question} [y/N] "))?;
    if matches!(answer.trim(), "y" | "Y" | "yes") {
        Ok(())
    } else {
        Err(AppError::InvalidArg("nothing was done".into()))
    }
}
