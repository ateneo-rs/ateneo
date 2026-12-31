// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use sqlx::PgPool;

const OBJECT: &str = "00000000-0000-4000-8000-000000000001";
const OTHER_OBJECT: &str = "00000000-0000-4000-8000-000000000002";
const NOT_NULL: &str = "23502";
const PROBLEM_DATED: &str = "storage_objects_problem_dated";
const PATH_MATCHES_VERSION: &str = "files_path_matches_version";
const REMOVED_AFTER_ADDED: &str = "files_removed_after_added";
const ERROR_ONLY_WHEN_FAILED: &str = "files_error_only_when_failed";
const FAILED_PAGES_FIT: &str = "files_failed_pages_fit";
const PENDING_WITHOUT_FAILED_PAGES: &str = "files_pending_without_failed_pages";
const SOME_PAGE_READ: &str = "files_some_page_read";

struct NewFile {
    path: String,
    sha512: String,
    size: i64,
    media_type: &'static str,
    name: String,
    pages: i32,
    active: Option<bool>,
    added_in: i32,
    removed_in: Option<i32>,
    text_status: &'static str,
    text_error: Option<String>,
    failed_pages: i32,
    created_by: Option<String>,
}

fn path(version: i32, number: u32) -> String {
    format!("v{version}/content/{number:032x}.pdf")
}

fn file(number: u32) -> NewFile {
    NewFile {
        path: path(1, number),
        sha512: format!("{number:0128x}"),
        size: 1,
        media_type: "application/pdf",
        name: "tesis.pdf".to_string(),
        pages: 3,
        active: Some(false),
        added_in: 1,
        removed_in: None,
        text_status: "pending",
        text_error: None,
        failed_pages: 0,
        created_by: None,
    }
}

async fn add_object(pool: &PgPool, id: Option<&str>, head: i32) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO storage_objects (id, head) VALUES ($1::uuid, $2)")
        .bind(id)
        .bind(head)
        .execute(pool)
        .await
        .map(|_| ())
}

async fn add_file(pool: &PgPool, object: &str, file: NewFile) -> sqlx::Result<String> {
    sqlx::query_scalar(
        "INSERT INTO files (object_id, content_path, sha512, size_bytes, media_type, \
             original_name, pages, active_content, added_in, removed_in, text_status, \
             text_error, failed_pages, created_by) \
         VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14::uuid) \
         RETURNING id::text",
    )
    .bind(object)
    .bind(file.path)
    .bind(file.sha512)
    .bind(file.size)
    .bind(file.media_type)
    .bind(file.name)
    .bind(file.pages)
    .bind(file.active)
    .bind(file.added_in)
    .bind(file.removed_in)
    .bind(file.text_status)
    .bind(file.text_error)
    .bind(file.failed_pages)
    .bind(file.created_by)
    .fetch_one(pool)
    .await
}

async fn add_text(
    pool: &PgPool,
    file: &str,
    page: i32,
    text: &str,
    source: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO file_texts (file_id, page, text, source) VALUES ($1::uuid, $2, $3, $4)",
    )
    .bind(file)
    .bind(page)
    .bind(text)
    .bind(source)
    .execute(pool)
    .await
    .map(|_| ())
}

async fn with_objects(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
    add_object(pool, Some(OBJECT), 1).await.unwrap();
    add_object(pool, Some(OTHER_OBJECT), 1).await.unwrap();
}

fn broken_rule(result: sqlx::Result<impl Sized>) -> String {
    let error = result.err().expect("the row should be rejected");
    let error = error.as_database_error().expect("a database error");
    match error.constraint() {
        Some(name) => name.to_string(),
        None => error.code().unwrap().into_owned(),
    }
}

#[sqlx::test(migrations = false)]
async fn objects_need_an_id_and_a_positive_version(pool: PgPool) {
    with_objects(&pool).await;

    let repeated = add_object(&pool, Some(OBJECT), 1).await;
    assert_eq!(broken_rule(repeated), "storage_objects_pkey");
    let without_id = add_object(&pool, None, 1).await;
    assert_eq!(broken_rule(without_id), NOT_NULL);
    for head in [0, -1] {
        let id = "00000000-0000-4000-8000-000000000003";
        let result = add_object(&pool, Some(id), head).await;
        assert_eq!(broken_rule(result), "storage_objects_head_check", "{head}");
    }
}

#[sqlx::test(migrations = false)]
async fn object_problems_need_a_code_and_a_date(pool: PgPool) {
    with_objects(&pool).await;
    let report = |problem: Option<String>, dated: bool| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE storage_objects \
                 SET problem = $2, problem_at = CASE WHEN $3 THEN now() END \
                 WHERE id = $1::uuid",
            )
            .bind(OBJECT)
            .bind(problem)
            .bind(dated)
            .execute(&pool)
            .await
        }
    };
    let code = || Some("missing_file".to_string());

    report(code(), true).await.unwrap();
    report(Some("a".repeat(100)), true).await.unwrap();
    report(None, false).await.unwrap();

    assert_eq!(broken_rule(report(code(), false).await), PROBLEM_DATED);
    assert_eq!(broken_rule(report(None, true).await), PROBLEM_DATED);
    for bad in [
        "",
        "Missing_File",
        "missing file",
        "missing_",
        "missing_file\n",
        "v1/content/tesis.pdf",
        "C:\\datos",
        &"a".repeat(101),
    ] {
        let result = report(Some(bad.to_string()), true).await;
        assert_eq!(
            broken_rule(result),
            "storage_objects_problem_check",
            "{bad:?}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn content_paths_have_a_fixed_format(pool: PgPool) {
    with_objects(&pool).await;
    add_file(&pool, OBJECT, file(1)).await.unwrap();
    let name = format!("{:032x}", 2);
    let letters = "ABCDEF".repeat(6);

    for bad in [
        format!("v1/content/../{name}.pdf"),
        format!("v1/../content/{name}.pdf"),
        format!("v1/content/{name}.pdf\n"),
        format!("v1/content/{name}.exe"),
        format!("v1/content/{name}.PDF"),
        format!("v1/content/{name}"),
        format!("v1/content/{name}0.pdf"),
        format!("v1/content/{}.pdf", &name[1..]),
        format!("v1/content/{}.pdf", &letters[..32]),
        format!("v1/content\\{name}.pdf"),
        format!("v1/{name}.pdf"),
        "v1/content/tesis.pdf".to_string(),
        "v1/".to_string(),
    ] {
        let wrong = NewFile {
            path: bad.clone(),
            ..file(2)
        };
        let result = add_file(&pool, OBJECT, wrong).await;
        assert_eq!(broken_rule(result), "files_content_path_check", "{bad:?}");
    }
    for bad in [
        String::new(),
        format!("/v1/content/{name}.pdf"),
        format!("C:\\v1\\content\\{name}.pdf"),
        format!("../v1/content/{name}.pdf"),
        format!("v0/content/{name}.pdf"),
        format!("v01/content/{name}.pdf"),
        format!("V1/content/{name}.pdf"),
        format!("\nv1/content/{name}.pdf"),
    ] {
        let wrong = NewFile {
            path: bad.clone(),
            ..file(2)
        };
        let rule = broken_rule(add_file(&pool, OBJECT, wrong).await);
        assert!(
            [PATH_MATCHES_VERSION, "files_content_path_check"].contains(&rule.as_str()),
            "{bad:?}: {rule}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn content_paths_match_the_version_that_added_them(pool: PgPool) {
    with_objects(&pool).await;
    let added = |version: i32, added_in: i32| NewFile {
        path: path(version, 1),
        added_in,
        ..file(1)
    };

    add_file(&pool, OBJECT, added(12, 12)).await.unwrap();

    for (version, added_in) in [(1, 12), (12, 1), (1, 2)] {
        let result = add_file(&pool, OTHER_OBJECT, added(version, added_in)).await;
        assert_eq!(broken_rule(result), PATH_MATCHES_VERSION);
    }
}

#[sqlx::test(migrations = false)]
async fn content_paths_are_unique_in_each_object(pool: PgPool) {
    with_objects(&pool).await;
    let same_path = || NewFile {
        path: path(1, 1),
        ..file(2)
    };

    add_file(&pool, OBJECT, file(1)).await.unwrap();
    add_file(&pool, OTHER_OBJECT, same_path()).await.unwrap();

    let repeated = add_file(&pool, OBJECT, same_path()).await;
    assert_eq!(broken_rule(repeated), "files_object_id_content_path_key");
}

#[sqlx::test(migrations = false)]
async fn checksums_are_128_lowercase_hex_characters(pool: PgPool) {
    with_objects(&pool).await;
    let with_sum = |number: u32, sha512: String| NewFile {
        sha512,
        ..file(number)
    };

    add_file(&pool, OBJECT, with_sum(1, "0f".repeat(64)))
        .await
        .unwrap();

    for bad in [
        String::new(),
        "a".repeat(127),
        "a".repeat(129),
        "A".repeat(128),
        "g".repeat(128),
        format!("{}\n", "a".repeat(128)),
    ] {
        let result = add_file(&pool, OBJECT, with_sum(2, bad.clone())).await;
        assert_eq!(broken_rule(result), "files_sha512_check", "{bad:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn files_are_pdf_with_size_and_pages(pool: PgPool) {
    with_objects(&pool).await;
    let large = NewFile {
        size: 5_000_000_000,
        pages: 1,
        ..file(1)
    };
    add_file(&pool, OBJECT, large).await.unwrap();

    for size in [0, -1] {
        let wrong = NewFile { size, ..file(2) };
        let result = add_file(&pool, OBJECT, wrong).await;
        assert_eq!(broken_rule(result), "files_size_bytes_check", "{size}");
    }
    let without_pages = NewFile {
        pages: 0,
        text_status: "failed",
        text_error: Some("page_limit".to_string()),
        ..file(2)
    };
    let result = add_file(&pool, OBJECT, without_pages).await;
    assert_eq!(broken_rule(result), "files_pages_check");
    for media_type in ["", "text/html", "application/PDF", "application/pdf "] {
        let wrong = NewFile {
            media_type,
            ..file(2)
        };
        let result = add_file(&pool, OBJECT, wrong).await;
        assert_eq!(
            broken_rule(result),
            "files_media_type_check",
            "{media_type:?}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn original_names_are_short_and_without_control_characters(pool: PgPool) {
    with_objects(&pool).await;
    let named = |number: u32, name: &str| NewFile {
        name: name.to_string(),
        ..file(number)
    };

    for (number, name) in (1..).zip(["a", "Tesis ñandú (versión 2) – 日本.pdf", &"ñ".repeat(255)])
    {
        add_file(&pool, OBJECT, named(number, name)).await.unwrap();
    }

    for bad in [
        "",
        &"ñ".repeat(256),
        "tesis\t.pdf",
        "tesis\n.pdf",
        "tesis\r.pdf",
        "tesis\u{1b}[31m.pdf",
        "tesis\u{7f}.pdf",
        "tesis\u{85}.pdf",
        "tesis\u{61c}.pdf",
        "tesis\u{200e}.pdf",
        "tesis\u{200f}.pdf",
        "tesis\u{202a}.pdf",
        "tesis\u{202e}fdp.exe",
        "tesis\u{2066}.pdf",
        "tesis\u{2069}.pdf",
    ] {
        let result = add_file(&pool, OBJECT, named(9, bad)).await;
        assert_eq!(broken_rule(result), "files_original_name_check", "{bad:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn active_content_must_be_stated(pool: PgPool) {
    with_objects(&pool).await;
    let stated = |number: u32, active: Option<bool>| NewFile {
        active,
        ..file(number)
    };

    add_file(&pool, OBJECT, stated(1, Some(true)))
        .await
        .unwrap();
    add_file(&pool, OBJECT, stated(2, Some(false)))
        .await
        .unwrap();

    let unknown = add_file(&pool, OBJECT, stated(3, None)).await;
    assert_eq!(broken_rule(unknown), NOT_NULL);
    let omitted = sqlx::query(
        "INSERT INTO files (object_id, content_path, sha512, size_bytes, media_type, \
             original_name, pages, added_in) \
         VALUES ($1::uuid, $2, $3, 1, 'application/pdf', 'tesis.pdf', 1, 1)",
    )
    .bind(OBJECT)
    .bind(path(1, 4))
    .bind("a".repeat(128))
    .execute(&pool)
    .await;
    assert_eq!(broken_rule(omitted), NOT_NULL);
}

#[sqlx::test(migrations = false)]
async fn files_are_removed_after_they_are_added(pool: PgPool) {
    with_objects(&pool).await;
    let removed = |number: u32, removed_in: i32| NewFile {
        path: path(2, number),
        added_in: 2,
        removed_in: Some(removed_in),
        ..file(number)
    };

    add_file(&pool, OBJECT, removed(1, 3)).await.unwrap();

    for removed_in in [2, 1, 0, -1] {
        let result = add_file(&pool, OBJECT, removed(2, removed_in)).await;
        assert_eq!(broken_rule(result), REMOVED_AFTER_ADDED, "{removed_in}");
    }
}

#[sqlx::test(migrations = false)]
async fn current_content_is_not_repeated_in_an_object(pool: PgPool) {
    with_objects(&pool).await;
    let same_content = |number: u32| NewFile {
        sha512: "a".repeat(128),
        ..file(number)
    };
    let first = add_file(&pool, OBJECT, same_content(1)).await.unwrap();

    add_file(&pool, OTHER_OBJECT, same_content(1))
        .await
        .unwrap();
    let repeated = add_file(&pool, OBJECT, same_content(2)).await;
    assert_eq!(broken_rule(repeated), "files_current_content_key");

    sqlx::query("UPDATE files SET removed_in = 2 WHERE id = $1::uuid")
        .bind(&first)
        .execute(&pool)
        .await
        .unwrap();
    add_file(&pool, OBJECT, same_content(2)).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn text_errors_go_only_with_failed(pool: PgPool) {
    with_objects(&pool).await;
    let state = |number: u32, text_status: &'static str, text_error: Option<&str>| NewFile {
        text_status,
        text_error: text_error.map(ToString::to_string),
        ..file(number)
    };

    for (number, status) in (1..).zip(["pending", "done", "empty"]) {
        add_file(&pool, OBJECT, state(number, status, None))
            .await
            .unwrap();
        let result = add_file(&pool, OBJECT, state(9, status, Some("memory_limit"))).await;
        assert_eq!(broken_rule(result), ERROR_ONLY_WHEN_FAILED, "{status}");
    }
    add_file(&pool, OBJECT, state(4, "failed", Some("memory_limit")))
        .await
        .unwrap();

    let without_code = add_file(&pool, OBJECT, state(9, "failed", None)).await;
    assert_eq!(broken_rule(without_code), ERROR_ONLY_WHEN_FAILED);
    for bad in [
        "",
        "Memory",
        "memory limit",
        "memory_limit\n",
        "/datos/temporal",
        &"a".repeat(101),
    ] {
        let result = add_file(&pool, OBJECT, state(9, "failed", Some(bad))).await;
        assert_eq!(broken_rule(result), "files_text_error_check", "{bad:?}");
    }
    let unknown = add_file(&pool, OBJECT, state(9, "paused", None)).await;
    assert_eq!(broken_rule(unknown), "files_text_status_check");
}

#[sqlx::test(migrations = false)]
async fn failed_pages_fit_the_state_of_the_text(pool: PgPool) {
    with_objects(&pool).await;
    let state = |number: u32, text_status: &'static str, failed_pages: i32| NewFile {
        text_status,
        text_error: (text_status == "failed").then(|| "unreadable_pages".to_string()),
        failed_pages,
        ..file(number)
    };

    for (number, (status, failed)) in (1..).zip([
        ("pending", 0),
        ("done", 0),
        ("done", 2),
        ("empty", 2),
        ("failed", 0),
        ("failed", 3),
    ]) {
        add_file(&pool, OBJECT, state(number, status, failed))
            .await
            .unwrap();
    }

    for (status, failed, rule) in [
        ("pending", 1, PENDING_WITHOUT_FAILED_PAGES),
        ("done", 3, SOME_PAGE_READ),
        ("empty", 3, SOME_PAGE_READ),
        ("failed", 4, FAILED_PAGES_FIT),
        ("failed", -1, "files_failed_pages_check"),
    ] {
        let result = add_file(&pool, OBJECT, state(9, status, failed)).await;
        assert_eq!(broken_rule(result), rule, "{status} {failed}");
    }
}

#[sqlx::test(migrations = false)]
async fn objects_with_files_cannot_be_deleted(pool: PgPool) {
    with_objects(&pool).await;
    add_file(&pool, OBJECT, file(1)).await.unwrap();
    let delete = |id: &'static str| {
        sqlx::query("DELETE FROM storage_objects WHERE id = $1::uuid")
            .bind(id)
            .execute(&pool)
    };

    assert_eq!(broken_rule(delete(OBJECT).await), "files_object_id_fkey");
    assert_eq!(delete(OTHER_OBJECT).await.unwrap().rows_affected(), 1);

    let without_object = add_file(&pool, OTHER_OBJECT, file(1)).await;
    assert_eq!(broken_rule(without_object), "files_object_id_fkey");
}

#[sqlx::test(migrations = false)]
async fn deleting_an_account_keeps_its_files(pool: PgPool) {
    with_objects(&pool).await;
    let ana: String = sqlx::query_scalar(
        "INSERT INTO users (kind, display_name) VALUES ('staff', 'Ana Pérez') RETURNING id::text",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let uploaded = NewFile {
        created_by: Some(ana.clone()),
        ..file(1)
    };
    let id = add_file(&pool, OBJECT, uploaded).await.unwrap();
    let author = || {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT created_by::text FROM files WHERE id = $1::uuid",
        )
        .bind(&id)
        .fetch_one(&pool)
    };
    assert_eq!(author().await.unwrap(), Some(ana.clone()));

    sqlx::query("DELETE FROM users WHERE id = $1::uuid")
        .bind(&ana)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(author().await.unwrap(), None);
}

#[sqlx::test(migrations = false)]
async fn page_texts_are_unique_by_page_and_source(pool: PgPool) {
    with_objects(&pool).await;
    let id = add_file(&pool, OBJECT, file(1)).await.unwrap();

    for (page, source) in [(1, "pdf"), (1, "ocr"), (2, "pdf")] {
        add_text(&pool, &id, page, "texto", source).await.unwrap();
    }

    let repeated = add_text(&pool, &id, 1, "otro", "pdf").await;
    assert_eq!(broken_rule(repeated), "file_texts_pkey");
    for page in [0, -1] {
        let result = add_text(&pool, &id, page, "texto", "pdf").await;
        assert_eq!(broken_rule(result), "file_texts_page_check", "{page}");
    }
    let unknown = add_text(&pool, &id, 3, "texto", "manual").await;
    assert_eq!(broken_rule(unknown), "file_texts_source_check");
    let without_file = add_text(&pool, OBJECT, 1, "texto", "pdf").await;
    assert_eq!(broken_rule(without_file), "file_texts_file_id_fkey");
}

#[sqlx::test(migrations = false)]
async fn page_texts_have_a_limit_and_no_control_characters(pool: PgPool) {
    const LIMIT: usize = 1_048_576;
    with_objects(&pool).await;
    let id = add_file(&pool, OBJECT, file(1)).await.unwrap();

    for (page, text) in (1..).zip([
        "Título\n\tPrimera línea: ñandú, 日本, 25 €",
        &"a".repeat(LIMIT),
        &"ñ".repeat(LIMIT / 2),
    ]) {
        add_text(&pool, &id, page, text, "pdf").await.unwrap();
    }

    for bad in [
        String::new(),
        "a".repeat(LIMIT + 1),
        format!("{}ñ", "a".repeat(LIMIT - 1)),
        "uno\rdos".to_string(),
        "uno\r\ndos".to_string(),
        "uno\u{1}dos".to_string(),
        "uno\u{8}dos".to_string(),
        "uno\u{b}dos".to_string(),
        "uno\u{c}dos".to_string(),
        "uno\u{1b}[31mdos".to_string(),
        "uno\u{7f}dos".to_string(),
        "uno\u{85}dos".to_string(),
        "uno\u{9f}dos".to_string(),
    ] {
        let result = add_text(&pool, &id, 9, &bad, "pdf").await;
        let start: String = bad.chars().take(20).collect();
        assert_eq!(broken_rule(result), "file_texts_text_check", "{start:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn deleting_a_file_removes_its_text(pool: PgPool) {
    with_objects(&pool).await;
    let first = add_file(&pool, OBJECT, file(1)).await.unwrap();
    let second = add_file(&pool, OBJECT, file(2)).await.unwrap();
    for id in [&first, &second] {
        add_text(&pool, id, 1, "texto", "pdf").await.unwrap();
        add_text(&pool, id, 2, "texto", "ocr").await.unwrap();
    }

    sqlx::query("DELETE FROM files WHERE id = $1::uuid")
        .bind(&first)
        .execute(&pool)
        .await
        .unwrap();

    let left: Vec<String> =
        sqlx::query_scalar("SELECT file_id::text FROM file_texts ORDER BY page")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(left, [second.clone(), second]);
}
