use crate::backup::{backup_dir, fmt_bytes, slug, stamp, valid_stamp};
use crate::builds::docker_check;
use crate::database::mongo::{is_expression, mongo_shell, mongo_tool, query_script, CheckCfg};
use crate::database::mongo_backup::valid_dump_name;
use crate::database::redis::{mask_redis, parse_redis, redis_probe_script, redis_verdict};
use crate::deployment::config::DeployCfg;
use crate::deployment::environment::env_restart_command;
use crate::deployment::node::{has_build_script, restart_command, SOURCE_DEPLOY_SKIPS};
use crate::files::{clean_name, parse_listing, remote_path_ok};
use crate::process::{error_lines, run_from_file, run_to_file};
use crate::proxy::{clean_proxy, load_proxy, skips_proxy, store_proxy};
use crate::servers::{kind_of, load_custom, store_custom, validate_custom, Custom, BUILTIN};
use crate::ssh::{mux_dir, ssh_mux_opts, ssh_opts, Target};
use crate::storage::initialize;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn mem() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    initialize(&db).unwrap();
    db
}
fn c(key: &str, name: &str, kind: &str) -> Custom {
    Custom {
        key: key.into(),
        name: name.into(),
        kind: kind.into(),
    }
}
#[test]
fn builtin_api_and_database_services() {
    let db = Connection::open_in_memory().unwrap();
    initialize(&db).unwrap();
    for key in ["postgres", "dotnet", "backend"] {
        assert_eq!(kind_of(&db, 1, key).as_deref(), Some(key));
    }
}
#[test]
fn custom_services_keep_keys_and_clean_up() {
    let db = mem();
    store_custom(
        &db,
        1,
        vec![c("", "Client Backend", "backend"), c("", "Redis", "other")],
    )
    .unwrap();
    let first = load_custom(&db, 1);
    assert_eq!(first[0].key, "c1");
    assert_eq!(first[1].key, "c2");
    assert_eq!(kind_of(&db, 1, "c2").as_deref(), Some("other"));
    assert_eq!(kind_of(&db, 1, "mongo").as_deref(), Some("mongo"));
    assert_eq!(kind_of(&db, 1, "c9"), None);
    assert_eq!(kind_of(&db, 2, "c1"), None);
    db.execute("INSERT INTO settings VALUES('deploy.1.c2','{}')", [])
        .unwrap();
    // Forged key "mongo" is re-keyed; c1 keeps its key; c2 removed.
    store_custom(
        &db,
        1,
        vec![
            c("c1", "Client Backend", "backend"),
            c("mongo", "Evil", "ui"),
        ],
    )
    .unwrap();
    let now = load_custom(&db, 1);
    assert_eq!(now[0].key, "c1");
    assert_eq!(now[1].key, "c3");
    let left: i64 = db
        .query_row(
            "SELECT count(*) FROM settings WHERE key='deploy.1.c2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}
#[test]
fn custom_validation_and_probe() {
    assert!(validate_custom(&[c("", "", "backend")]).is_err());
    assert!(validate_custom(&[c("", "A", "unknown")]).is_err());
    let db = mem();
    for kind in BUILTIN {
        let rows = vec![c("", "Test", kind)];
        validate_custom(&rows).unwrap();
        store_custom(&db, 1, rows).unwrap();
        let key = load_custom(&db, 1)[0].key.clone();
        assert_eq!(kind_of(&db, 1, &key).as_deref(), Some(kind));
    }
    assert!(validate_custom(&[c("", "A", "ui"), c("", "a", "other")]).is_err());
    assert!(validate_custom(&[c("", "A", "ui"), c("", "B", "other")]).is_ok());
}
#[cfg(unix)]
#[test]
fn one_off_ssh_commands_share_a_connection() {
    use std::os::unix::fs::PermissionsExt;
    let direct = Target {
        dest: "u@h".into(),
        key: None,
        proxy: None,
    };
    let via = Target {
        dest: "u@h".into(),
        key: None,
        proxy: Some("127.0.0.1:2080".into()),
    };
    let a = ssh_mux_opts(false, &direct);
    let b = ssh_mux_opts(false, &via);
    assert!(
        a.contains(&"ControlMaster=auto".to_string())
            && a.contains(&"ControlPersist=5m".to_string())
    );
    let path = |v: &Vec<String>| {
        v.iter()
            .find(|o| o.starts_with("ControlPath="))
            .cloned()
            .unwrap()
    };
    // Proxy and direct connections never share a socket; sockets stay short and private.
    assert_ne!(path(&a), path(&b));
    assert!(path(&a).len() < 90 && path(&a).ends_with("-%C"));
    let dir = mux_dir().unwrap();
    assert_eq!(fs::metadata(dir).unwrap().permissions().mode() & 0o077, 0);
    // The interactive terminal keeps its own connection.
    assert!(!ssh_opts(true, &direct)
        .iter()
        .any(|o| o.starts_with("Control")));
}
#[test]
fn mongo_runs_in_docker_or_on_host() {
    let host = CheckCfg {
        mode: "host".into(),
        ..Default::default()
    };
    assert_eq!(
        mongo_shell(&host, false, "--quiet").unwrap(),
        "mongosh --quiet"
    );
    let docker = CheckCfg::default();
    assert_eq!(
        mongo_shell(&docker, true, "x").unwrap(),
        "docker exec -i mongo mongosh x"
    );
    let bad = CheckCfg {
        container: "a;b".into(),
        ..Default::default()
    };
    assert!(mongo_shell(&bad, false, "x").is_err());
}
#[test]
fn restore_names_and_dirs_are_checked() {
    assert!(valid_stamp("20261213-104530") && valid_stamp("1765600000"));
    assert!(
        !valid_stamp("")
            && !valid_stamp("../etc")
            && !valid_stamp("a/b")
            && !valid_stamp("2026 12")
    );
    assert!(backup_dir("relative/path", "s", "API").is_err());
    assert!(backup_dir("", "s", "API").is_err());
    assert_eq!(
        backup_dir("/b", "VPN MY", "API").unwrap(),
        PathBuf::from("/b/VPN-MY-API")
    );
}
#[test]
fn backup_names_are_folder_safe() {
    assert_eq!(slug("VPN MY (Main server)"), "VPN-MY--Main-server");
    assert_eq!(slug("../.."), "server");
    assert_eq!(slug("API"), "API");
    let t = stamp();
    assert!(!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'-'));
}
#[test]
fn env_restart_prefers_pm2() {
    let cfg = |pm2: &str, restart: &str| DeployCfg {
        remote: "/r".into(),
        outdir: "dist".into(),
        pm2: pm2.into(),
        restart: restart.into(),
        envpath: String::new(),
        exclude: String::new(),
        backup: String::new(),
        ..Default::default()
    };
    let c = env_restart_command(&cfg("my-api", "docker restart x")).unwrap();
    assert!(c.starts_with("bash -lc '") && c.ends_with("pm2 restart my-api --update-env'"));
    // nvm and the usual node folders are loaded before pm2 runs.
    assert!(c.contains("nvm.sh") && c.contains("/usr/local/bin"));
    assert!(restart_command("my-api", "").ends_with("pm2 restart my-api'"));
    assert!(restart_command("my-api", "docker restart x").ends_with("docker restart x'"));
    assert!(env_restart_command(&cfg("", "docker restart x")).is_err());
    assert!(env_restart_command(&cfg("a;rm -rf /", "")).is_err());
}
#[test]
fn listing_parses_types_and_names() {
    let mut raw = b"/var/www\n".to_vec();
    raw.extend(b"d\td\t4096\t1700000000.5\t755\tapp\0");
    raw.extend(b"f\tf\t12\t1700000001.0\t644\tmy file.txt\0");
    raw.extend(b"l\td\t7\t1700000002.0\t777\tcurrent\0");
    raw.extend(b"l\tN\t7\t1700000003.0\t777\tbroken\0");
    raw.extend(b"f\tf\t1\t1.0\t600\ttab\tname\0");
    let d = parse_listing(&raw).unwrap();
    assert_eq!(d.path, "/var/www");
    assert_eq!(d.entries.len(), 5);
    assert_eq!(d.entries[0].kind, "dir");
    assert_eq!(d.entries[1].name, "my file.txt");
    assert_eq!(d.entries[1].size, 12);
    assert_eq!(d.entries[2].kind, "dir");
    assert!(d.entries[2].link);
    assert_eq!(d.entries[3].kind, "other");
    assert_eq!(d.entries[4].name, "tab\tname");
    assert!(!d.truncated);
    assert!(parse_listing(b"no newline").is_err());
}
#[test]
fn file_names_are_checked() {
    assert!(clean_name("a b.txt"));
    assert!(!clean_name(".."));
    assert!(!clean_name("a/b"));
    assert!(!clean_name("a\nb"));
    assert!(remote_path_ok("/root/my dir"));
    assert!(!remote_path_ok("/a\nb"));
}
#[test]
fn proxy_address_and_options() {
    assert_eq!(
        clean_proxy(" socks5://127.0.0.1:2080 ").unwrap(),
        "127.0.0.1:2080"
    );
    assert_eq!(clean_proxy("proxy.local:1080").unwrap(), "proxy.local:1080");
    for bad in [
        "",
        "127.0.0.1",
        ":2080",
        "a b:1",
        "x:0",
        "x:70000",
        "-oFoo:1",
        "a;b:1",
        "h:1 %h",
    ] {
        assert!(clean_proxy(bad).is_err(), "{bad}");
    }
    let mut t = Target {
        dest: "u@h".into(),
        key: None,
        proxy: None,
    };
    assert!(!ssh_opts(false, &t)
        .iter()
        .any(|o| o.contains("ProxyCommand")));
    t.proxy = Some("127.0.0.1:2080".into());
    assert!(
        ssh_opts(false, &t).contains(&"ProxyCommand=nc -X 5 -x 127.0.0.1:2080 %h %p".to_string())
    );
    let db = mem();
    assert_eq!(load_proxy(&db), ("127.0.0.1:2080".to_string(), false));
    store_proxy(&db, "10.0.0.5:1080", true).unwrap();
    assert_eq!(load_proxy(&db), ("10.0.0.5:1080".to_string(), true));
    store_proxy(&db, "10.0.0.5:1080", false).unwrap();
    assert!(!load_proxy(&db).1);
}
#[test]
fn skip_proxy_flag() {
    let db = mem();
    assert!(!skips_proxy(&db, 1));
    db.execute("INSERT INTO settings VALUES('noproxy.1','1')", [])
        .unwrap();
    assert!(skips_proxy(&db, 1));
    assert!(!skips_proxy(&db, 2));
}
#[test]
fn docker_check_reports_missing_and_stopped() {
    let wait = std::time::Duration::from_secs(5);
    let e = docker_check(Path::new("/nonexistent/docker"), wait).unwrap_err();
    assert!(e.contains("not installed"), "{e}");
    // `false` exits with an error, like a docker CLI whose engine is not running.
    let e = docker_check(Path::new("/usr/bin/false"), wait).unwrap_err();
    assert!(e.contains("not running"), "{e}");
    assert!(docker_check(Path::new("/usr/bin/true"), wait).is_ok());
}
#[test]
fn source_deploy_only_when_there_is_no_build_script() {
    let dir =
        std::env::temp_dir().join(format!("server-manager-build-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let d = dir.to_str().unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"scripts":{"dev":"nodemon server.js"}}"#,
    )
    .unwrap();
    assert!(!has_build_script(d).unwrap());
    fs::write(
        dir.join("package.json"),
        r#"{"scripts":{"build":"vite build"}}"#,
    )
    .unwrap();
    assert!(has_build_script(d).unwrap());
    fs::remove_file(dir.join("package.json")).unwrap();
    assert!(has_build_script(d).is_err());
    fs::remove_dir(&dir).unwrap();
    assert!(
        SOURCE_DEPLOY_SKIPS.contains(&"/.env") && SOURCE_DEPLOY_SKIPS.contains(&"node_modules")
    );
}
#[test]
fn redis_connection_strings() {
    let c = parse_redis("redis://127.0.0.1:6379").unwrap();
    assert_eq!(
        (c.host.as_str(), c.port, c.user, c.pass),
        ("127.0.0.1", 6379, None, None)
    );
    let c = parse_redis("redis://:p%40ss@localhost/2").unwrap();
    assert_eq!(
        (c.host.as_str(), c.port, c.pass.as_deref()),
        ("localhost", 6379, Some("p@ss"))
    );
    let c = parse_redis("redis://bob:x@r.example.com:6380").unwrap();
    assert_eq!((c.user.as_deref(), c.port), (Some("bob"), 6380));
    assert!(parse_redis("rediss://h").is_err() && parse_redis("http://h").is_err());
    assert!(parse_redis("redis://h:0").is_err() && parse_redis("redis://;rm:1").is_err());
    assert_eq!(mask_redis("redis://u:secret@h:1"), "redis://u:****@h:1");
    assert_eq!(mask_redis("redis://:secret@h"), "redis://:****@h");
    assert_eq!(mask_redis("redis://h:1"), "redis://h:1");
}
#[test]
fn redis_replies_are_read() {
    let c = parse_redis("redis://127.0.0.1").unwrap();
    let ok = "+PONG\n$20\n# Server\nredis_version:7.0.15\nuptime_in_seconds:176400\nused_memory_human:1.20M\nconnected_clients:4\n+OK\n";
    let v = redis_verdict(ok, &c).unwrap();
    assert!(
        v.contains("running")
            && v.contains("7.0.15")
            && v.contains("2d 1h")
            && v.contains("1.20M")
            && v.contains("4 clients")
    );
    assert!(redis_verdict("SERVER_MANAGER_NO_CONNECT\n", &c)
        .unwrap_err()
        .contains("NOT running"));
    assert!(redis_verdict("-NOAUTH Authentication required.\n", &c)
        .unwrap()
        .contains("needs a password"));
    assert!(
        redis_verdict("-WRONGPASS invalid username-password pair\n", &c)
            .unwrap()
            .contains("did not accept")
    );
    assert!(redis_verdict("garbage", &c).is_err());
    let with_pw = parse_redis("redis://:a'b@h").unwrap();
    let script = redis_probe_script(&with_pw);
    assert!(!script.contains("a'b") && script.contains("/dev/tcp/h/6379"));
}
#[test]
fn dumps_are_streamed_and_tools_run_in_docker_or_host() {
    let docker = CheckCfg::default();
    assert_eq!(
        mongo_tool(&docker, true, "mongodump", "--gzip").unwrap(),
        "docker exec -i mongo mongodump --gzip"
    );
    let host = CheckCfg {
        mode: "host".into(),
        ..Default::default()
    };
    assert_eq!(
        mongo_tool(&host, false, "mongodump", "x").unwrap(),
        "mongodump x"
    );
    let path =
        std::env::temp_dir().join(format!("server-manager-dump-test-{}", std::process::id()));
    let f = fs::File::create(&path).unwrap();
    let mut c = Command::new("sh");
    c.args(["-c", "cat; echo oops >&2; exit 3"]);
    let (st, err) = run_to_file(c, None, Some("password: \"x\"\n".into()), f).unwrap();
    assert_eq!(st.code(), Some(3));
    assert!(err.contains("oops"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "password: \"x\"\n");
    fs::remove_file(&path).unwrap();
    assert_eq!(fmt_bytes(512), "512 B");
    assert_eq!(fmt_bytes(5 * 1024 * 1024), "5.0 MB");
}
#[test]
fn queries_run_directly_not_through_eval() {
    assert!(is_expression("db.users.find({ a: 1 })"));
    assert!(is_expression("db.users.find({ a: 1 });\n"));
    assert!(is_expression(
        "// note; here\ndb.users.find({ a: \"x;y\" })\n  .limit(2)"
    ));
    assert!(is_expression("db.users.countDocuments()"));
    assert!(!is_expression(
        "{ const c = db.users; printjson(c.find().toArray()); }"
    ));
    assert!(!is_expression("const c = db.users"));
    assert!(!is_expression("db.a.find(); db.b.find()"));
    assert!(!is_expression("// only a comment"));
    let s = query_script("", "shop", "db.users.find({});");
    assert!(s.contains("db = db.getSiblingDB(\"shop\");"));
    assert!(s.contains("let __r = (\ndb.users.find({})\n);"));
    assert!(!s.contains("eval("));
    let s = query_script("", "shop", "{ printjson(1); }");
    assert!(s.ends_with("{ printjson(1); }\n") && !s.contains("__r"));
}
#[test]
fn dump_names_are_checked_and_restore_streams_a_file() {
    assert!(valid_dump_name(
        "20261213-203000-db_client_x128_promo.archive.gz"
    ));
    assert!(
        !valid_dump_name("../a.archive.gz")
            && !valid_dump_name("a/b.archive.gz")
            && !valid_dump_name("x.tar")
            && !valid_dump_name(".h.archive.gz")
    );
    let path = std::env::temp_dir().join(format!(
        "server-manager-restore-test-{}",
        std::process::id()
    ));
    fs::write(&path, "dumpdata").unwrap();
    let mut c = Command::new("sh");
    c.args(["-c", "cat; echo hi >&2"]);
    let out = run_from_file(c, None, fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "dumpdata");
    assert!(String::from_utf8_lossy(&out.stderr).contains("hi"));
    fs::remove_file(&path).unwrap();
}
#[test]
fn error_lines_pick_the_failures() {
    let text = "Restoring...\nA.cs(1,2): error CS1002: ; expected [x.csproj]\nA.cs(1,2): error CS1002: ; expected [x.csproj]\nBuild FAILED.\n";
    assert_eq!(
        error_lines(text, 5),
        "A.cs(1,2): error CS1002: ; expected [x.csproj]\nBuild FAILED."
    );
    assert_eq!(error_lines("a\nb\nc", 2), "b\nc");
}
