use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub store_path: PathBuf,
    pub signing_key_file: PathBuf,
    pub internal_origin: String,
    public_dir: PathBuf,
}

fn project_root() -> PathBuf {
    // work/ root = direktori berjalan server (cwd). Fallback: parent dari server-rust.
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("lib").exists() && cwd.join("app").exists() {
        cwd
    } else if cwd.join("server-rust").exists() {
        cwd
    } else if let Some(parent) = cwd.parent() {
        if parent.join("lib").exists() {
            parent.to_path_buf()
        } else {
            cwd
        }
    } else {
        cwd
    }
}

impl Config {
    pub fn load() -> Self {
        let root = project_root();
        let port = std::env::var("PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(3000);
        let store_path = std::env::var("KATALIS_STORE_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| root.join(".data").join("katalis-store.json"));
        let signing_key_file = root.join(".data").join(".signing-key");
        let internal_origin =
            std::env::var("KATALIS_INTERNAL_ORIGIN").unwrap_or_else(|_| "http://127.0.0.1:3102".into());
        Self {
            port,
            store_path,
            signing_key_file,
            internal_origin,
            public_dir: root.join("public"),
        }
    }

    pub fn public_images_dir(&self) -> PathBuf {
        self.public_dir.join("images")
    }

    pub fn is_production(&self) -> bool {
        std::env::var("NODE_ENV").as_deref() == Ok("production")
    }
}
