//! Packaged CLI dispatch and live Reddit commands routed through Tauri/WKWebView.

use crate::browser::Browser;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use tauri::{AppHandle, Manager};

pub enum Command {
    Comments { url: String, id: String, sort: String, branches: usize },
    FetchPost { url: String },
    FeedSearch {
        query: String,
        subreddit: String,
        sort: String,
        period: String,
        pages: usize,
    },
    Listing {
        subreddit: String,
        sort: String,
        period: String,
        pages: usize,
    },
    Search {
        query: String,
        subreddit: Option<String>,
        sort: String,
        period: String,
        smart: bool,
    },
}

pub struct Request {
    pub data_dir: Option<PathBuf>,
    pub command: Command,
}

pub enum Mode {
    Legacy,
    WebSearch { query: String, subreddit: Option<String> },
    Live(Request),
    Running {
        data_dir: Option<PathBuf>,
        request: serde_json::Value,
    },
}

fn exit_code(success: bool) -> i32 {
    if success {
        0
    } else {
        1
    }
}

fn error_output(command: &str, requested: serde_json::Value, error: &str) -> serde_json::Value {
    json!({"ok":false,"command":command,"requested":requested,"error":error})
}

fn take_value(args: &[String], index: &mut usize, option: &str) -> Result<String, String> {
    let value = args
        .get(*index + 1)
        .filter(|value| !value.starts_with("--"))
        .ok_or_else(|| format!("{option} requires a value"))?;
    *index += 2;
    Ok(value.clone())
}

pub fn has_running_flag(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg == "--running" || arg.starts_with("--running="))
}

pub fn dispatch(args: &[String], running_supported: bool) -> Result<Mode, String> {
    let mut remaining = Vec::new();
    let mut data_dir = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--data-dir" {
            if data_dir.is_some() {
                return Err("--data-dir may be specified once".into());
            }
            let value = take_value(args, &mut index, "--data-dir")?;
            if value.is_empty() {
                return Err("--data-dir requires a nonempty directory".into());
            }
            data_dir = Some(PathBuf::from(value));
        } else {
            remaining.push(args[index].clone());
            index += 1;
        }
    }
    // A malformed running request must not fall through to a cache-opening CLI.
    if has_running_flag(&remaining) {
        if !running_supported {
            return Err("--running is only supported on Unix".into());
        }
        let fields: Vec<_> = remaining.iter().map(String::as_str).collect();
        let request = match fields.as_slice() {
            ["--running", "library", "list"] => json!({"v":1,"op":"library_list"}),
            ["--running", "search", query]
                if !query.starts_with("--") && !query.trim().is_empty() =>
            {
                json!({"v":1,"op":"search_cached","query":query})
            }
            _ => {
                return Err(
                    "Usage: --cli [--data-dir DIR] --running library list | search QUERY".into(),
                );
            }
        };
        return Ok(Mode::Running { data_dir, request });
    }
    let Some((verb, args)) = remaining.split_first() else {
        return Ok(Mode::Legacy);
    };
    if verb == "search-web" {
        let (query, subreddit) = match args {
            [q] => (q.clone(), None),
            [q, flag, scope] if flag == "--subreddit" => (q.clone(), Some(scope.clone())),
            _ => return Err("Usage: search-web QUERY [--subreddit NAME]".into()),
        };
        reddit_offline::web_search::search_url(&query, subreddit.as_deref(), false)?;
        return Ok(Mode::WebSearch { query, subreddit });
    }
    if verb == "fetch-comments" {
        let Some((url, options)) = args.split_first() else {
            return Err("Usage: fetch-comments REDDIT_POST_URL [--sort SORT] [--branches 0..8]".into());
        };
        let link = reddit_offline::web_search::discussion(url, None)
            .filter(|link| link.anchor.is_none()).ok_or("Expected a Reddit discussion URL")?;
        let id = link.id.ok_or("Missing post id")?;
        let mut sort = None;
        let mut branches = None;
        for pair in options.chunks(2) {
            match pair {
                [flag, value] if flag == "--sort" && sort.is_none()
                    && (value == "more" || reddit_offline::browsing::comment_sort_query(value).is_some()) => {
                    sort = Some(value.clone());
                }
                [flag, value] if flag == "--branches" && branches.is_none() => {
                    branches = Some(value.parse::<usize>().ok().filter(|n| *n <= 8).ok_or("Use 0 to 8 branches")?);
                }
                _ => return Err("Unknown or repeated comment download option".into()),
            }
        }
        let command = Command::Comments { url: link.url, id, sort: sort.unwrap_or_else(|| "more".into()), branches: branches.unwrap_or(0) };
        return Ok(Mode::Live(Request { data_dir, command }));
    }
    if verb == "fetch-post" {
        let [url] = args else { return Err("Usage: fetch-post REDDIT_POST_URL".into()) };
        let link = reddit_offline::web_search::discussion(url, None).ok_or("Expected a Reddit post URL")?;
        return Ok(Mode::Live(Request { data_dir, command: Command::FetchPost { url: link.url } }));
    }
    if !matches!(verb.as_str(), "fetch-reddit" | "search-reddit" | "search-feed") {
        return Ok(Mode::Legacy);
    }
    let positional = args
        .first()
        .filter(|value| !value.starts_with("--"))
        .cloned()
        .ok_or_else(|| format!("{verb} requires a subreddit or query"))?;
    let listing = verb != "search-reddit";
    let mut sort = if listing {
        "hot".to_owned()
    } else {
        "relevance".to_owned()
    };
    let mut period = if listing {
        "day".to_owned()
    } else {
        "all".to_owned()
    };
    let mut subreddit = None;
    let mut smart = true;
    let mut pages = if verb == "search-feed" { 5usize } else { 1 };
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--sort" => sort = take_value(args, &mut index, "--sort")?,
            "--period" => period = take_value(args, &mut index, "--period")?,
            "--pages" if listing => {
                pages = take_value(args, &mut index, "--pages")?
                    .parse()
                    .map_err(|_| "--pages must be between 1 and 20")?;
                if !(1..=20).contains(&pages) {
                    return Err("--pages must be between 1 and 20".into());
                }
            }
            "--subreddit" if verb != "fetch-reddit" => {
                subreddit = Some(take_value(args, &mut index, "--subreddit")?);
            }
            "--smart" if verb == "search-reddit" => {
                smart = true;
                index += 1;
            }
            "--no-smart" if verb == "search-reddit" => {
                smart = false;
                index += 1;
            }
            option => return Err(format!("Unknown option for {verb}: {option}")),
        }
    }
    if !matches!(
        period.as_str(),
        "hour" | "day" | "week" | "month" | "year" | "all"
    ) {
        return Err("--period must be hour, day, week, month, year, or all".into());
    }
    let command = if listing {
        if !matches!(sort.as_str(), "hot" | "new" | "top" | "rising") {
            return Err("--sort must be hot, new, top, or rising".into());
        }
        if verb == "search-feed" {
            reddit_offline::search_query::FeedQuery::new(&positional)?;
            Command::FeedSearch {
                query: positional,
                subreddit: subreddit.unwrap_or_else(|| "popular".into()),
                sort,
                period,
                pages,
            }
        } else {
            Command::Listing {
                subreddit: positional,
                sort,
                period,
                pages,
            }
        }
    } else {
        if !matches!(sort.as_str(), "relevance" | "new" | "top" | "comments") {
            return Err("--sort must be relevance, new, top, or comments".into());
        }
        Command::Search {
            query: positional,
            subreddit,
            sort,
            period,
            smart,
        }
    };
    Ok(Mode::Live(Request { data_dir, command }))
}

pub async fn search_web(query: String, subreddit: Option<String>) -> i32 {
    let requested = json!({"query":query,"subreddit":subreddit});
    let result = crate::search_web(query, subreddit).await;
    let success = result.is_ok();
    match result {
        Ok(rows) => println!("{}", json!({"ok":true,"command":"search-web","requested":requested,"result":rows})),
        Err(error) => println!("{}", error_output("search-web", requested, &error)),
    }
    exit_code(success)
}

async fn download_comments(
    browser: &Arc<Browser>, url: &str, id: &str, sort: &str, branches: usize,
) -> Result<reddit_offline::desktop::Snapshot, String> {
    let sorts = if sort == "more" { vec!["top", "new", "old", "controversial", "best"] } else { vec![sort] };
    for ranking in sorts {
        crate::acquire_comment_listing(browser, id, ranking, Some(url)).await?;
        let post = browser.store.read(id).map_err(|e| e.to_string())?.ok_or("Missing discussion")?;
        eprintln!("comments: sort={ranking} cached={}", post.comments.len());
        if post.comment_count.is_some_and(|n| n as usize == post.comments.len()) { break; }
    }
    let (page, owners) = browser.store.selected_thread_snapshot(id).map_err(|e| e.to_string())?;
    let post = page.threads.first().ok_or("Missing discussion")?;
    let owners: std::collections::HashSet<_> = owners.into_iter().collect();
    eprintln!("comments: eligible={}", owners.len());
    if branches == 0 || owners.is_empty() || post.comment_count.is_some_and(|n| n as usize == post.comments.len()) {
        return Ok(page);
    }
    let mut replies = std::collections::HashMap::new();
    for comment in &post.comments {
        *replies.entry(comment.parent_id.as_str()).or_insert(0usize) += 1;
    }
    let mut pending: Vec<_> = post.comments.iter().filter(|c| owners.contains(&c.id)).collect();
    pending.sort_by_key(|c| std::cmp::Reverse(replies.get(c.id.as_str()).copied().unwrap_or(0)));
    let mut failures = 0;
    for comment in pending.into_iter().take(branches) {
        match browser.fetch_comment_page(id.to_owned(), comment.id.clone()).await {
            Ok(result) => {
                eprintln!("comments: added={}", result.added);
                failures = 0;
                if result.thread.comment_count.is_some_and(|n| n as usize == result.thread.comments.len()) { break; }
            }
            Err(error) if error.contains("Focused response had no usable descendants") => {
                eprintln!("comments: added=0 (no usable replies)");
                failures = 0;
            }
            Err(error) => {
                eprintln!("Comment branch failed: {error}");
                failures += 1;
                if failures >= 2 { break; }
            }
        }
    }
    browser.store.selected_thread_snapshot(id).map(|(snapshot, _)| snapshot).map_err(|e| e.to_string())
}

pub async fn run(app: AppHandle, browser: Arc<Browser>, request: Request) {
    let (verb, requested, result) = match request.command {
        Command::Comments { url, id, sort, branches } => {
            let result = download_comments(&browser, &url, &id, &sort, branches).await;
            ("fetch-comments", json!({"url":url,"sort":sort,"branches":branches}), result)
        }
        Command::FetchPost { url } => {
            let result = crate::open_link_post(app.state(), app.state(), url.clone()).await;
            ("fetch-post", json!({"url":url}), result.map(|download| download.snapshot))
        }
        Command::FeedSearch { query, subreddit, sort, period, pages } => {
            let result = crate::search_feed_operation(
                &browser, &query, &subreddit, &sort, &period, pages,
            ).await;
            (
                "search-feed",
                json!({"query":query,"subreddit":subreddit,"sort":sort,"period":period,"pages":pages}),
                result,
            )
        }
        Command::Listing {
            subreddit,
            sort,
            period,
            pages,
        } => {
            let result = crate::fetch_subreddit_pages_operation(&browser, &subreddit, &sort, &period, pages).await;
            (
                "fetch-reddit",
                json!({"subreddit":subreddit,"sort":sort,"period":period,"pages":pages}),
                result,
            )
        }
        Command::Search {
            query,
            subreddit,
            sort,
            period,
            smart,
        } => {
            let result = crate::search_reddit_operation(
                &browser,
                None,
                &query,
                subreddit.as_deref(),
                &sort,
                &period,
                smart,
            )
            .await;
            (
                "search-reddit",
                json!({"query":query,"subreddit":subreddit,"sort":sort,"period":period,"smart":smart}),
                result,
            )
        }
    };
    match result {
        Ok(snapshot) => {
            let threads = snapshot.threads.len();
            let output = json!({"ok":true,"command":verb,"requested":requested,"thread_count":threads,"result":snapshot});
            println!(
                "{}",
                serde_json::to_string(&output).unwrap_or_else(|_| "{}".into())
            );
            app.exit(exit_code(true));
        }
        Err(error) => {
            println!("{}", error_output(verb, requested, &error));
            app.exit(exit_code(false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{dispatch, error_output, exit_code, Command, Mode, Request};
    use serde_json::json;

    fn live(args: &[String]) -> Request {
        let Mode::Live(request) = dispatch(args, cfg!(unix)).unwrap() else {
            panic!("expected a live CLI request");
        };
        request
    }

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn local_api_running_dispatch_accepts_shared_options_before_or_after() {
        for (command, expected) in [
            (
                args(&["--data-dir", "/tmp/library", "--running", "library", "list"]),
                json!({"v":1,"op":"library_list"}),
            ),
            (
                args(&[
                    "--running", "search", "cached comment", "--data-dir", "/tmp/library",
                ]),
                json!({"v":1,"op":"search_cached","query":"cached comment"}),
            ),
        ] {
            let Mode::Running { data_dir, request } = dispatch(&command, true).unwrap() else {
                panic!("expected a running CLI request");
            };
            assert_eq!(
                data_dir.as_deref(),
                Some(std::path::Path::new("/tmp/library"))
            );
            assert_eq!(request, expected);
        }
        assert!(matches!(
            dispatch(&args(&["--running", "library", "list"]), true),
            Ok(Mode::Running { data_dir: None, .. })
        ));
    }

    #[test]
    fn local_api_running_dispatch_rejects_bad_args_before_legacy() {
        for command in [
            &["--running"][..],
            &["--running=true", "library", "list"],
            &["--running", "library", "list", "--data-dir"],
            &["--data-dir", "--running", "library", "list"],
            &["--data-dir", "", "--running", "library", "list"],
            &[
                "--data-dir", "/tmp/a", "--running", "library", "list", "--data-dir", "/tmp/b",
            ],
            &["--running", "library", "remove", "t3_post"],
            &["--running", "search", "--sort"],
            &["--running", "search", ""],
            &["library", "list", "--running"],
            &["--running", "--running", "library", "list"],
        ] {
            assert!(
                dispatch(&args(command), true).is_err(),
                "accepted {command:?}"
            );
        }
    }

    #[test]
    fn local_api_running_dispatch_rejects_non_unix() {
        match dispatch(
            &args(&["--data-dir", "/tmp/library", "--running", "library", "list"]),
            false,
        ) {
            Err(error) => assert!(error.contains("Unix")),
            Ok(_) => panic!("non-Unix request must not reach any CLI mode"),
        }
    }

    #[test]
    fn live_listing_cli_keeps_defaults_and_data_directory() {
        let args = [
            "fetch-reddit".into(),
            "soccer".into(),
            "--data-dir".into(),
            "/tmp/hrungnir-cli".into(),
        ];
        let request = live(&args);
        assert_eq!(
            request.data_dir.as_deref().unwrap(),
            std::path::Path::new("/tmp/hrungnir-cli")
        );
        assert!(
            matches!(request.command, Command::Listing { subreddit, sort, period, pages } if subreddit == "soccer" && sort == "hot" && period == "day" && pages == 1)
        );
    }

    #[test]
    fn live_listing_cli_accepts_leading_data_directory_and_options() {
        let args = [
            "--data-dir".into(),
            "/tmp/hrungnir-cli".into(),
            "fetch-reddit".into(),
            "all".into(),
            "--sort".into(),
            "top".into(),
            "--period".into(),
            "week".into(),
        ];
        let request = live(&args);
        assert_eq!(
            request.data_dir.as_deref().unwrap(),
            std::path::Path::new("/tmp/hrungnir-cli")
        );
        assert!(
            matches!(request.command, Command::Listing { subreddit, sort, period, pages } if subreddit == "all" && sort == "top" && period == "week" && pages == 1)
        );
    }

    #[test]
    fn live_listing_cli_page_count_is_bounded_for_paging_checks() {
        let args = ["fetch-reddit".into(), "soccer".into(), "--pages".into(), "2".into()];
        let request = live(&args);
        assert!(matches!(request.command, Command::Listing { pages: 2, .. }));
        for count in ["0", "21", "many"] {
            let args = ["fetch-reddit".into(), "soccer".into(), "--pages".into(), count.into()];
            assert!(dispatch(&args, cfg!(unix)).is_err());
        }
    }

    #[test]
    fn comment_cli_accepts_only_bounded_rankings_and_post_addresses() {
        let url = "https://reddit.com/r/rust/comments/abc123/title/";
        let args = ["fetch-comments",url,"--sort","new","--branches","3"].map(String::from);
        assert!(matches!(live(&args).command, Command::Comments { sort, branches:3, .. } if sort == "new"));
        for args in [vec!["fetch-comments", url, "--sort", "new&limit=1000"],
            vec!["fetch-comments", url, "--branches", "9"], vec!["fetch-comments", url, "--sort"],
            vec!["fetch-comments","https://reddit.com/r/rust/comments/abc123/title/c1/"]] {
            assert!(dispatch(&args.into_iter().map(String::from).collect::<Vec<_>>(), true).is_err());
        }
    }

    #[test]
    fn web_search_and_post_cli_keep_scope_and_reject_non_discussions() {
        let args = ["search-web", "learn", "--subreddit", "rust"].map(String::from);
        assert!(matches!(dispatch(&args, cfg!(unix)).unwrap(), Mode::WebSearch { subreddit: Some(s), .. } if s == "rust"));
        let args = ["fetch-post", "https://reddit.com/r/rust/comments/abc123/"].map(String::from);
        assert!(matches!(live(&args).command, Command::FetchPost { url } if url.contains("/comments/abc123/")));
        let bad = ["fetch-post", "https://reddit.com/r/rust/"].map(String::from);
        assert!(dispatch(&bad, cfg!(unix)).is_err());
    }

    #[test]
    fn feed_search_defaults_to_popular_and_preserves_listing_options() {
        let request = live(&["search-feed".into(), "goal".into()]);
        assert!(matches!(request.command, Command::FeedSearch { subreddit, sort, pages: 5, .. }
            if subreddit == "popular" && sort == "hot"));
        let args = ["search-feed", "late goal", "--subreddit", "soccer", "--sort", "new", "--pages", "3"]
            .map(String::from);
        assert!(matches!(live(&args).command, Command::FeedSearch { query, subreddit, sort, pages: 3, .. }
            if query == "late goal" && subreddit == "soccer" && sort == "new"));
        for option in [["--pages", "21"], ["--sort", "comments"], ["--pages", "0"]] {
            let args = ["search-feed", "goal", option[0], option[1]].map(String::from);
            assert!(dispatch(&args, cfg!(unix)).is_err());
        }
    }

    #[test]
    fn live_search_cli_preserves_query_scope_options_and_smart_choice() {
        let args = [
            "search-reddit".into(),
            "blue team goal".into(),
            "--subreddit".into(),
            "soccer".into(),
            "--sort".into(),
            "new".into(),
            "--period".into(),
            "week".into(),
            "--no-smart".into(),
        ];
        let request = live(&args);
        assert!(
            matches!(request.command, Command::Search { query, subreddit, sort, period, smart } if query == "blue team goal" && subreddit.as_deref() == Some("soccer") && sort == "new" && period == "week" && !smart)
        );
    }

    #[test]
    fn local_cli_search_does_not_dispatch_to_live_acquisition() {
        let args = [
            "--data-dir".into(),
            "/tmp/local-cache".into(),
            "search".into(),
            "rust".into(),
        ];
        assert!(matches!(dispatch(&args, cfg!(unix)), Ok(Mode::Legacy)));
    }

    #[test]
    fn live_cli_rejects_invalid_inputs_and_emits_structured_errors() {
        let missing = ["fetch-reddit".into()];
        assert!(dispatch(&missing, cfg!(unix)).is_err());
        let duplicate = [
            "fetch-reddit".into(),
            "soccer".into(),
            "--data-dir".into(),
            "/tmp/a".into(),
            "--data-dir".into(),
            "/tmp/b".into(),
        ];
        assert!(dispatch(&duplicate, cfg!(unix)).is_err());
        let invalid_sort = [
            "fetch-reddit".into(),
            "soccer".into(),
            "--sort".into(),
            "relevance".into(),
        ];
        assert!(dispatch(&invalid_sort, cfg!(unix)).is_err());
        let output = error_output(
            "fetch-reddit",
            json!({"subreddit":"soccer"}),
            "native acquisition failed",
        );
        assert_eq!(output["ok"], false);
        assert_eq!(output["error"], "native acquisition failed");
        assert_eq!(exit_code(false), 1);
        assert_eq!(exit_code(true), 0);
    }
}
