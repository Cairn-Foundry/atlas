// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icon of a file, by what it is: its name first, then its folder, then its extension.

use crate::icons::{Icon, file_icon};

const TYPESCRIPT: Icon = file_icon(
    "M1.5 4L6.5 4M4 4L4 12M14.4 5.4C13.9 4.5 13.1 4 12 4C10.6 4 9.6 4.8 9.6 6C9.6 8.7 14.5 7.3 14.5 10C14.5 11.2 13.5 12 12.1 12C10.9 12 10 11.5 9.5 10.6",
);
const JAVASCRIPT: Icon = file_icon(
    "M6 4L6 9.6C6 11.2 5.1 12 3.8 12C2.6 12 1.8 11.4 1.5 10.3M14.4 5.4C13.9 4.5 13.1 4 12 4C10.6 4 9.6 4.8 9.6 6C9.6 8.7 14.5 7.3 14.5 10C14.5 11.2 13.5 12 12.1 12C10.9 12 10 11.5 9.5 10.6",
);
const REACT: Icon = file_icon(
    "M8 5.4C11.6 5.4 14.5 6.6 14.5 8C14.5 9.4 11.6 10.6 8 10.6C4.4 10.6 1.5 9.4 1.5 8C1.5 6.6 4.4 5.4 8 5.4ZM10.25 6.7C12.05 9.82 12.46 12.93 11.25 13.63C10.04 14.33 7.55 12.42 5.75 9.3C3.95 6.18 3.54 3.07 4.75 2.37C5.96 1.67 8.45 3.58 10.25 6.7ZM10.25 9.3C8.45 12.42 5.96 14.33 4.75 13.63C3.54 12.93 3.95 9.82 5.75 6.7C7.55 3.58 10.04 1.67 11.25 2.37C12.46 3.07 12.05 6.18 10.25 9.3ZM7.6 8H8.4",
);
const VUE: Icon = file_icon("M1.5 2.5L8 13.5L14.5 2.5M5 2.5L8 7.7L11 2.5");
const SVELTE: Icon = file_icon(
    "M12.8 5.4C12.8 3 9.9 1.7 7.9 3L4.9 4.9C2.9 6.2 3.2 9 5.3 9.6M3.2 10.6C3.2 13 6.1 14.3 8.1 13L11.1 11.1C13.1 9.8 12.8 7 10.7 6.4M9.8 5.8L6.2 10.2",
);
const HTML: Icon = file_icon("M5 4L1.5 8L5 12M11 4L14.5 8L11 12M9.2 2.8L6.8 13.2");
const CSS: Icon = file_icon("M6.2 2L4.6 14M11.4 2L9.8 14M2.5 5.7H14M2 10.3H13.5");
const SASS: Icon =
    file_icon("M12.8 3.6C11.6 1.4 4.4 2.6 4.4 5.6C4.4 8.2 11 7.8 11 11C11 13.4 7.6 14.6 5 13.2M13.5 9.5V9.6");
const PYTHON: Icon = file_icon(
    "M8 7.2H4.6C2.8 7.2 2 8 2 9.4C2 10.8 2.8 11.6 4.4 11.6M5.2 4.6V3.8C5.2 2.4 6.2 1.8 8 1.8C9.8 1.8 10.8 2.4 10.8 3.8V5.6C10.8 6.8 10 7.2 8 7.2M8 8.8H11.4C13.2 8.8 14 8 14 6.6C14 5.2 13.2 4.4 11.6 4.4M10.8 11.4V12.2C10.8 13.6 9.8 14.2 8 14.2C6.2 14.2 5.2 13.6 5.2 12.2V10.4C5.2 9.2 6 8.8 8 8.8",
);
const RUST: Icon = file_icon(
    "M8 3.6A4.4 4.4 0 1 1 8 12.4A4.4 4.4 0 1 1 8 3.6ZM8 6.6A1.4 1.4 0 1 1 8 9.4A1.4 1.4 0 1 1 8 6.6ZM8 1.3V3.6M8 12.4V14.7M1.3 8H3.6M12.4 8H14.7M3.3 3.3L4.9 4.9M11.1 11.1L12.7 12.7M12.7 3.3L11.1 4.9M4.9 11.1L3.3 12.7",
);
const GO: Icon = file_icon(
    "M6.5 5.5C6 4.5 5.2 4 4.2 4C2.5 4 1.5 5.5 1.5 8C1.5 10.5 2.5 12 4.2 12C5.7 12 6.5 11 6.5 9.4L6.5 8.5L4.5 8.5M12 4C10.5 4 9.5 5.5 9.5 8C9.5 10.5 10.5 12 12 12C13.5 12 14.5 10.5 14.5 8C14.5 5.5 13.5 4 12 4Z",
);
const JAVA: Icon = file_icon(
    "M3 7H11V10.4C11 12.2 9.8 13.2 7 13.2C4.2 13.2 3 12.2 3 10.4ZM11 7.8H12.2C13.6 7.8 13.9 11 11 10.8M5.4 4.8C6.6 3.8 4.6 3 5.8 1.8M8.6 4.8C9.8 3.8 7.8 3 9 1.8",
);
const KOTLIN: Icon = file_icon("M3 2.5V13.5M13 2.5L3 11.5M7.6 7.4L13 13.5");
const SWIFT: Icon = file_icon(
    "M2 9.4C5.4 11.8 8.6 11.6 10.4 10.4C7.4 8.4 5 5.8 3.8 3.4C6.4 6 8.6 7.4 10 8.2C10.2 5.8 9.6 4 8.8 2.4C12 4.4 13.6 7.6 12.8 10.4C13.8 11.6 14 12.6 13.8 13.6C12.8 12.6 11.8 12.6 10.8 13C7.4 14.2 3.8 12.6 2 9.4Z",
);
const RUBY: Icon = file_icon("M4.5 2.5H11.5L14.5 6.3L8 13.8L1.5 6.3ZM1.5 6.3H14.5M5.6 6.3L8 13.4L10.4 6.3L8 2.7Z");
const PHP: Icon = file_icon(
    "M1.5 12L1.5 4L4.1 4C5.6 4 6.5 4.9 6.5 6.4C6.5 7.9 5.6 8.8 4.1 8.8L1.5 8.8M9.5 4L9.5 12M14.5 4L14.5 12M9.5 8L14.5 8",
);
const C: Icon = file_icon(
    "M12.6 4.6C11.7 3.1 10.2 2.2 8.4 2.2C5.2 2.2 3 4.5 3 8C3 11.5 5.2 13.8 8.4 13.8C10.2 13.8 11.7 12.9 12.6 11.4",
);
const CPP: Icon = file_icon(
    "M6.5 5.5C6 4.5 5.2 4 4.2 4C2.5 4 1.5 5.5 1.5 8C1.5 10.5 2.5 12 4.2 12C5.2 12 6 11.5 6.5 10.5M9.5 8L14.5 8M12 5.5L12 10.5",
);
const CSHARP: Icon = file_icon(
    "M6.5 5.5C6 4.5 5.2 4 4.2 4C2.5 4 1.5 5.5 1.5 8C1.5 10.5 2.5 12 4.2 12C5.2 12 6 11.5 6.5 10.5M10.9 5L10.3 11M13.7 5L13.1 11M9.5 6.9L14.5 6.9M9.5 9.2L14.5 9.2",
);
const ELIXIR: Icon = file_icon(
    "M8.4 1.8C6 4.6 3.6 7 3.6 10C3.6 12.6 5.6 14.2 8 14.2C10.4 14.2 12.4 12.6 12.4 10.2C12.4 7.4 9 6.2 8.4 1.8ZM6.2 10.6C6.4 11.6 7.2 12 8 12",
);
const SHELL: Icon = file_icon("M2.5 4L6.5 8L2.5 12M8.5 12H13.5");
const NOTEBOOK: Icon = file_icon("M4 1.8H13V14.2H4ZM2.4 4.6H5.2M2.4 8H5.2M2.4 11.4H5.2M8 5.4H10.6M8 8H10.6");

const JSON: Icon = file_icon(
    "M6 2.5C4.4 2.5 4 3.2 4 4.6V6C4 7.2 3.4 8 2.2 8C3.4 8 4 8.8 4 10V11.4C4 12.8 4.4 13.5 6 13.5M10 2.5C11.6 2.5 12 3.2 12 4.6V6C12 7.2 12.6 8 13.8 8C12.6 8 12 8.8 12 10V11.4C12 12.8 11.6 13.5 10 13.5",
);
const YAML: Icon = file_icon("M2 3.5H7M5 8H14M5 12.5H11M2 8V8.1M2 12.5V12.6");
const CONFIG: Icon = file_icon(
    "M2 4.5H8.4M12.2 4.5H14M2 11.5H3.8M7.6 11.5H14M10.3 2.7A1.8 1.8 0 1 1 10.3 6.3A1.8 1.8 0 1 1 10.3 2.7ZM5.7 9.7A1.8 1.8 0 1 1 5.7 13.3A1.8 1.8 0 1 1 5.7 9.7Z",
);
const XML: Icon = file_icon("M5 4L1.5 8L5 12M11 4L14.5 8L11 12M8 8V8.1");
const ENVIRONMENT: Icon = file_icon("M5 7.4A3.3 3.3 0 1 1 5 14A3.3 3.3 0 1 1 5 7.4ZM7.4 8.4L13.8 2M11 4.8L13.4 7.2");
const DATABASE: Icon = file_icon(
    "M8 1.8C11 1.8 13 2.7 13 4C13 5.3 11 6.2 8 6.2C5 6.2 3 5.3 3 4C3 2.7 5 1.8 8 1.8ZM3 4V12C3 13.3 5 14.2 8 14.2C11 14.2 13 13.3 13 12V4M3 8C3 9.3 5 10.2 8 10.2C11 10.2 13 9.3 13 8",
);
const TABLE: Icon = file_icon("M2 2.8H14V13.2H2ZM2 6.3H14M2 9.8H14M6.4 2.8V13.2");
const GRAPHQL: Icon = file_icon("M8 1.8L13.4 4.9V11.1L8 14.2L2.6 11.1V4.9ZM8 1.8L13.4 11.1H2.6Z");
const PROTOBUF: Icon = file_icon("M5.4 3L1.8 8L5.4 13M10.6 3L14.2 8L10.6 13M5.4 8H10.6");
const PRISMA: Icon = file_icon("M7.6 1.8L13.4 11.6L5.8 14.2L2.6 10.4ZM7.6 1.8L5.8 14.2");

const MARKDOWN: Icon = file_icon("M1.6 12V4L4.8 8.2L8 4V12M12.2 4V12M9.9 9.6L12.2 12L14.5 9.6");
const TEXT: Icon = file_icon("M2.5 3.5H13.5M2.5 6.5H13.5M2.5 9.5H13.5M2.5 12.5H8.5");
const PDF: Icon = file_icon(
    "M3 13C6 11.6 8.6 6.6 8 2.8C7.8 1.6 6.4 1.8 6.6 3.4C7 7 9.6 10.6 12.8 11.2C14.4 11.4 14.2 9.6 12.6 9.6C9.4 9.6 5.6 10.6 3.2 12.2C1.8 13.2 2.4 14 3 13Z",
);
const README: Icon = file_icon(
    "M8 4.2C6.6 3 4.6 2.6 1.8 2.8V12.4C4.6 12.2 6.6 12.6 8 13.8C9.4 12.6 11.4 12.2 14.2 12.4V2.8C11.4 2.6 9.4 3 8 4.2ZM8 4.2V13.8",
);
const CHANGELOG: Icon = file_icon("M2.4 5.4A6 6 0 1 1 2 8.4M2 2.4V5.6H5.2M8 4.8V8.2L10.4 9.8");
const LICENSE: Icon =
    file_icon("M8 1.8A4.4 4.4 0 1 1 8 10.6A4.4 4.4 0 1 1 8 1.8ZM5.4 9.8L4.4 14.2L8 12.4L11.6 14.2L10.6 9.8");
const TRANSLATIONS: Icon = file_icon(
    "M8 1.8A6.2 6.2 0 1 1 8 14.2A6.2 6.2 0 1 1 8 1.8ZM1.8 8H14.2M8 1.8C4.4 5.4 4.4 10.6 8 14.2C11.6 10.6 11.6 5.4 8 1.8Z",
);

const IMAGE: Icon = file_icon("M2 2.8H14V13.2H2ZM2 11.2L5.8 7.4L9 10.6L10.8 8.8L14 12M10.6 5.6V5.7");
const VECTOR: Icon = file_icon(
    "M3.4 11.4C3.4 6.6 6 4 8 4C10 4 12.6 6.6 12.6 11.4M2 4H14M2 11.4H4.8V14.2H2ZM11.2 11.4H14V14.2H11.2ZM6.8 2.8H9.2V5.2H6.8Z",
);
const FONT: Icon = file_icon("M2.4 13.4L7.6 2.6H8.4L13.6 13.4M4.6 9.4H11.4M1.4 13.4H4M12 13.4H14.6");
const SOUND: Icon = file_icon("M2 6.8V9.2M5 4.4V11.6M8 2V14M11 5V11M14 6.8V9.2");
const VIDEO: Icon = file_icon("M2 3.2H14V12.8H2ZM6.6 5.8V10.2L10.2 8Z");
const ARCHIVE: Icon = file_icon("M2 2.6H14V6H2ZM3 6V13.4H13V6M6.4 9H9.6");
const BINARY: Icon = file_icon("M3.4 2H5.6V6.4H3.4ZM10.4 9.6H12.6V14H10.4ZM10 2.8L11.6 2V6.4M3 10.4L4.6 9.6V14");

const TEST: Icon = file_icon(
    "M6 1.8H10M6.8 1.8V6.2L3 12.2C2.4 13.2 3 14.2 4.2 14.2H11.8C13 14.2 13.6 13.2 13 12.2L9.2 6.2V1.8M4.8 10H11.2",
);
const PACKAGE: Icon =
    file_icon("M8 1.8L13.6 4.8V11.2L8 14.2L2.4 11.2V4.8ZM2.4 4.8L8 7.8L13.6 4.8M8 7.8V14.2M5.2 3.3L10.8 6.3");
const LOCK: Icon = file_icon("M3 7H13V14H3ZM5 7V4.8C5 3 6.2 1.8 8 1.8C9.8 1.8 11 3 11 4.8V7M8 9.8V11.2");
const GIT: Icon = file_icon(
    "M4.6 5.2V10.8M4.6 1.8A1.7 1.7 0 1 1 4.6 5.2A1.7 1.7 0 1 1 4.6 1.8ZM4.6 10.8A1.7 1.7 0 1 1 4.6 14.2A1.7 1.7 0 1 1 4.6 10.8ZM11.6 3.4A1.7 1.7 0 1 1 11.6 6.8A1.7 1.7 0 1 1 11.6 3.4ZM11.6 6.8C11.6 9.2 8 8.6 4.6 10",
);
const PIPELINE: Icon = file_icon(
    "M3.6 6.2A1.8 1.8 0 1 1 3.6 9.8A1.8 1.8 0 1 1 3.6 6.2ZM12.4 1.9A1.8 1.8 0 1 1 12.4 5.5A1.8 1.8 0 1 1 12.4 1.9ZM12.4 10.5A1.8 1.8 0 1 1 12.4 14.1A1.8 1.8 0 1 1 12.4 10.5ZM5.4 8H7M10.6 3.7H9.4C7.8 3.7 7 4.4 7 6V10C7 11.6 7.8 12.3 9.4 12.3H10.6",
);
const DOCKER: Icon = file_icon(
    "M1.6 8.4H14.4C14.4 11.8 11.6 13.6 7.6 13.6C4 13.6 1.6 11.8 1.6 8.4ZM3.6 5.6H6.2V8.4H3.6ZM6.2 5.6H8.8V8.4H6.2ZM8.8 5.6H11.4V8.4H8.8ZM6.2 2.8H8.8V5.6H6.2Z",
);
const TERRAFORM: Icon =
    file_icon("M2 2.6L6 4.8V9.2L2 7ZM6.8 5.2L10.8 7.4V11.8L6.8 9.6ZM14.4 5.2L11.4 7V11.2L14.4 9.4Z");
const CODE_RULES: Icon = file_icon("M5.2 2.4H10.8L14 8L10.8 13.6H5.2L2 8ZM5.6 8.2L7.4 10L10.6 6.4");
const MAKE: Icon = file_icon("M8.8 6.8L3 12.6C2.4 13.2 3.2 14.2 4 13.4L9.8 7.6M7 3.2L11 2.2L14.2 5.4L11.8 7.8Z");
const CERTIFICATE: Icon =
    file_icon("M8 1.6L13.4 3.8V7.6C13.4 10.8 11.4 13 8 14.4C4.6 13 2.6 10.8 2.6 7.6V3.8ZM8 6V9.4");
const LOG: Icon = file_icon("M2 3.5H2.1M2 8H2.1M2 12.5H2.1M5.5 3.5H14M5.5 8H14M5.5 12.5H10.5");
const OTHER: Icon = file_icon("M3.4 1.8H9L12.6 5.4V14.2H3.4ZM9 1.8V5.4H12.6");

/// The files whose name says more than their extension.
fn by_name(name: &str) -> Option<Icon> {
    let stem = name.split('.').next().unwrap_or(name);
    let is_lint = |start: &str| name.starts_with(start) || name.starts_with(&format!(".{start}"));
    Some(match name {
        "package.json" | "cargo.toml" | "pyproject.toml" | "composer.json" | "go.mod" | "gemfile" | "pom.xml"
        | "requirements.txt" => PACKAGE,
        "package-lock.json" | "npm-shrinkwrap.json" | "pnpm-lock.yaml" | "go.sum" => LOCK,
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep" => GIT,
        ".gitlab-ci.yml" | "jenkinsfile" => PIPELINE,
        ".editorconfig" | "clippy.toml" | "rustfmt.toml" => CODE_RULES,
        "makefile" | "justfile" | "cmakelists.txt" => MAKE,
        _ if ["eslint", "prettier", "stylelint", "biome"].into_iter().any(is_lint) => CODE_RULES,
        _ if stem == "readme" => README,
        _ if stem == "changelog" => CHANGELOG,
        _ if matches!(stem, "license" | "licence" | "copying") => LICENSE,
        _ if stem == "dockerfile" || name == ".dockerignore" || name.starts_with("docker-compose") => DOCKER,
        _ if name == ".env" || name.starts_with(".env.") => ENVIRONMENT,
        _ if [".test.", ".spec.", "_test."].iter().any(|mark| name.contains(mark)) => TEST,
        _ => return None,
    })
}

fn by_extension(extension: &str) -> Icon {
    match extension {
        "ts" | "mts" | "cts" => TYPESCRIPT,
        "js" | "mjs" | "cjs" => JAVASCRIPT,
        "tsx" | "jsx" => REACT,
        "vue" => VUE,
        "svelte" => SVELTE,
        "html" | "htm" => HTML,
        "css" => CSS,
        "scss" | "sass" | "less" => SASS,
        "py" => PYTHON,
        "rs" => RUST,
        "go" => GO,
        "java" => JAVA,
        "kt" | "kts" => KOTLIN,
        "swift" => SWIFT,
        "rb" => RUBY,
        "php" => PHP,
        "c" | "h" => C,
        "cpp" | "cc" | "cxx" | "hpp" => CPP,
        "cs" => CSHARP,
        "ex" | "exs" => ELIXIR,
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" => SHELL,
        "ipynb" => NOTEBOOK,
        "json" | "jsonc" | "json5" => JSON,
        "yml" | "yaml" => YAML,
        "toml" | "ini" | "conf" | "cfg" | "properties" => CONFIG,
        "xml" | "plist" => XML,
        "sql" | "sqlite" | "db" => DATABASE,
        "csv" | "tsv" | "xls" | "xlsx" => TABLE,
        "graphql" | "gql" => GRAPHQL,
        "proto" => PROTOBUF,
        "prisma" => PRISMA,
        "md" | "mdx" => MARKDOWN,
        "txt" => TEXT,
        "pdf" => PDF,
        "po" | "pot" | "xliff" | "ftl" | "arb" => TRANSLATIONS,
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "avif" | "tif" | "tiff" => IMAGE,
        "svg" => VECTOR,
        "woff" | "woff2" | "ttf" | "otf" | "eot" => FONT,
        "mp3" | "wav" | "ogg" | "flac" | "m4a" => SOUND,
        "mp4" | "webm" | "mov" | "avi" | "mkv" => VIDEO,
        "zip" | "tar" | "gz" | "tgz" | "7z" | "rar" | "jar" => ARCHIVE,
        "wasm" | "bin" | "exe" | "dll" | "so" | "dylib" => BINARY,
        "lock" => LOCK,
        "tf" | "tfvars" => TERRAFORM,
        "pem" | "crt" | "cer" | "key" | "p12" => CERTIFICATE,
        "log" => LOG,
        _ => OTHER,
    }
}

pub fn icon_of(path: &str) -> Icon {
    let path = path.to_lowercase();
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", &path));
    let is_in = |wanted: &[&str]| folders.split('/').any(|folder| wanted.contains(&folder));
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    if let Some(icon) = by_name(name) {
        return icon;
    }
    let is_data = matches!(extension, "json" | "yml" | "yaml");
    if is_data && folders.ends_with(".github/workflows") {
        return PIPELINE;
    }
    if is_data && is_in(&["locales", "i18n", "translations", "lang"]) {
        return TRANSLATIONS;
    }
    by_extension(extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_or_a_folder_says_more_than_an_extension() {
        for (path, expected) in [
            ("src/export.ts", TYPESCRIPT),
            ("src/export.test.ts", TEST),
            ("README.md", README),
            ("docs/guide.md", MARKDOWN),
            ("web/package.json", PACKAGE),
            ("package-lock.json", LOCK),
            ("Cargo.lock", LOCK),
            ("src/locales/fr.json", TRANSLATIONS),
            ("data/fr.json", JSON),
            (".github/workflows/ci.yml", PIPELINE),
            ("deploy/ci.yml", YAML),
            (".env.example", ENVIRONMENT),
            ("Dockerfile", DOCKER),
            (".prettierrc", CODE_RULES),
            ("eslint.config.js", CODE_RULES),
            ("bin/run", OTHER),
        ] {
            assert_eq!(icon_of(path), expected, "{path}");
        }
    }

    #[test]
    fn every_icon_can_be_drawn() {
        let extensions = [
            "ts", "js", "tsx", "vue", "svelte", "html", "css", "scss", "py", "rs", "go", "java", "kt", "swift", "rb",
            "php", "c", "cpp", "cs", "ex", "sh", "ipynb", "json", "yml", "toml", "xml", "sql", "csv", "graphql",
            "proto", "prisma", "md", "txt", "pdf", "po", "png", "svg", "woff2", "mp3", "mp4", "zip", "wasm", "lock",
            "tf", "pem", "log", "",
        ];
        let named = [
            README,
            CHANGELOG,
            LICENSE,
            ENVIRONMENT,
            TEST,
            PACKAGE,
            GIT,
            PIPELINE,
            DOCKER,
            CODE_RULES,
            MAKE,
        ];
        for icon in extensions.map(by_extension).into_iter().chain(named) {
            assert!(icon.is_drawable(), "{icon:?}");
        }
    }
}
