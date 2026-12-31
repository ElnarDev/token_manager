//! Servidor HTTP solo para desarrollo (debug). Expone los mismos comandos que Tauri
//! para que el navegador vea los datos reales. Escucha únicamente en 127.0.0.1 y
//! solo acepta peticiones cuyo Origin sea el servidor de Vite.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

use serde_json::Value;

use crate::{catalog, config, copilot, kiro, usage};

const ADDR: &str = "127.0.0.1:1421";
const ALLOWED_ORIGINS: [&str; 4] = [
    "http://localhost:1420",
    "http://127.0.0.1:1420",
    "http://localhost:5173",
    "http://127.0.0.1:5173",
];
const MAX_REQUEST: usize = 1024 * 1024;

pub fn start() {
    thread::spawn(|| {
        let listener = match TcpListener::bind(ADDR) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[dev_server] No se pudo abrir {ADDR}: {e}");
                return;
            }
        };
        eprintln!("[dev_server] Escuchando en http://{ADDR}");
        for stream in listener.incoming().flatten() {
            thread::spawn(move || {
                let _ = handle(stream);
            });
        }
    });
}

fn respond(stream: &mut TcpStream, status: &str, origin: Option<&str>, body: &str) -> std::io::Result<()> {
    let cors = match origin {
        Some(o) => format!(
            "Access-Control-Allow-Origin: {o}\r\nAccess-Control-Allow-Methods: POST, OPTIONS\r\nAccess-Control-Allow-Headers: content-type\r\nVary: Origin\r\n"
        ),
        None => String::new(),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\n{cors}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())
}

fn handle(mut stream: TcpStream) -> std::io::Result<()> {
    // Lee hasta el final de las cabeceras.
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > MAX_REQUEST {
            return respond(&mut stream, "413 Payload Too Large", None, "\"Petición demasiado grande\"");
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let mut origin: Option<String> = None;
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "origin" => origin = Some(v.trim().to_string()),
                "content-length" => content_length = v.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }

    // Solo orígenes conocidos (evita que otras webs lean datos o el token).
    let allowed = origin.as_deref().filter(|o| ALLOWED_ORIGINS.contains(o));
    if allowed.is_none() {
        return respond(&mut stream, "403 Forbidden", None, "\"Origen no permitido\"");
    }

    if method == "OPTIONS" {
        return respond(&mut stream, "204 No Content", allowed, "");
    }
    if content_length > MAX_REQUEST {
        return respond(&mut stream, "413 Payload Too Large", allowed, "\"Petición demasiado grande\"");
    }

    while buf.len() < header_end + content_length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = &buf[header_end..buf.len().min(header_end + content_length)];

    let Some(cmd) = path.strip_prefix("/invoke/").filter(|_| method == "POST") else {
        return respond(&mut stream, "404 Not Found", allowed, "\"Ruta no encontrada\"");
    };
    let args: Value = if body.is_empty() {
        Value::Null
    } else {
        match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => {
                let msg = serde_json::to_string(&format!("JSON inválido: {e}")).unwrap();
                return respond(&mut stream, "400 Bad Request", allowed, &msg);
            }
        }
    };

    match dispatch(cmd, &args) {
        Ok(value) => respond(&mut stream, "200 OK", allowed, &value.to_string()),
        Err(e) => respond(&mut stream, "500 Internal Server Error", allowed, &serde_json::to_string(&e).unwrap()),
    }
}

fn to_json<T: serde::Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

fn str_arg(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("Falta el argumento '{key}'"))
}

fn dispatch(cmd: &str, args: &Value) -> Result<Value, String> {
    use tauri::async_runtime::block_on;
    match cmd {
        "load_config" => to_json(config::load_config()?),
        "save_config" => {
            let cfg = serde_json::from_value(args.get("config").cloned().unwrap_or(Value::Null))
                .map_err(|e| format!("Configuración inválida: {e}"))?;
            to_json(config::save_config(&cfg)?)
        }
        "refresh_catalog" => to_json(block_on(catalog::refresh_catalog())?),
        "connect_github" => to_json(block_on(copilot::connect(str_arg(args, "token")?))?),
        "github_is_connected" => to_json(copilot::is_connected()?),
        "disconnect_github" => to_json(copilot::disconnect()?),
        "get_copilot_usage" => to_json(block_on(copilot::get_usage(&str_arg(args, "period")?))?),
        "github_login_start" => to_json(block_on(copilot::login_start())?),
        "github_login_poll" => to_json(block_on(copilot::login_poll(str_arg(args, "deviceCode")?))?),
        "get_copilot_quotas" => to_json(block_on(copilot::get_quotas())?),
        "github_accounts" => to_json(block_on(copilot::list_accounts())?),
        "github_remove_account" => to_json(copilot::remove_account(str_arg(args, "username")?)?),
        "get_kiro_usage" => to_json(kiro::get_usage()?),
        "get_overview" => to_json(usage::get_overview(&str_arg(args, "period")?)?),
        _ => Err(format!("Comando no soportado: {cmd}")),
    }
}
