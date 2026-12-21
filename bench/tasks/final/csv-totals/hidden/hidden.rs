use std::io::Write;
use std::process::{Command, Output, Stdio};

fn totals(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_totals"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

fn sums(input: &str) -> String {
    let o = totals(&["--by", "who", "--sum", "amount"], input.as_bytes());
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap().replace("\r\n", "\n")
}

#[test]
fn adds_and_sorts() {
    assert_eq!(sums("who,x,amount\nben,1,2\nana,1,1.5\nben,1,-0.25\n"), "ana,1.50\nben,1.75\n");
}

#[test]
fn many_small_amounts_are_exact() {
    let rows = "a,0.10\n".repeat(1_000_000);
    assert_eq!(sums(&format!("who,amount\n{rows}")), "a,100000.00\n");
}

#[test]
fn large_amounts_are_exact() {
    assert_eq!(sums("who,amount\na,90071992547409.93\na,0.01\nb,99999999999999999.99\nb,0.01\n"), "a,90071992547409.94\nb,100000000000000000.00\n");
}

#[test]
fn small_negative_totals_keep_the_sign() {
    assert_eq!(sums("who,amount\na,-0.05\nb,-1.5\nc,0.3\nc,-0.3\n"), "a,-0.05\nb,-1.50\nc,0.00\n");
}

#[test]
fn quoted_fields() {
    assert_eq!(sums("who,amount\n\"Doe, Jane\",\"1.00\"\n\"say \"\"hi\"\"\",2\n\"two\nlines\",3\r\n"), "\"Doe, Jane\",1.00\n\"say \"\"hi\"\"\",2.00\n\"two\nlines\",3.00\n");
}

#[test]
fn a_bad_amount_names_its_line() {
    for bad in ["x", "", "1.234", "NaN", "inf", "1e3", "1.", "--1", "1,5"] {
        let field = if bad.contains(',') { format!("\"{bad}\"") } else { bad.to_string() };
        let o = totals(&["--by", "who", "--sum", "amount"], format!("who,amount\n\"a\nb\",1\nc,{field}\nd,2\n").as_bytes());
        assert_eq!(o.status.code(), Some(1), "{bad:?}");
        assert!(o.stdout.is_empty(), "{bad:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains('4'), "{bad:?}: {}", String::from_utf8_lossy(&o.stderr));
    }
}

#[test]
fn only_a_header() {
    assert_eq!(sums("who,amount\n"), "");
}

#[test]
fn errors_name_the_cause() {
    let o = totals(&["--by", "team", "--sum", "amount"], b"who,amount\n");
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("team"));
    let o = totals(&["--by", "who", "--sum", "amount", "missing.csv"], b"");
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("missing.csv"));
    assert_eq!(totals(&["--by", "who"], b"").status.code(), Some(2));
}
