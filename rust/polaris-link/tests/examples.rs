//! The two example programs, run as programs. (`cargo test` builds them, but not if it is told to
//! run this test alone.)

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Program {
    child: Child,
    /// Held open: a terminal does not go away either.
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Program {
    fn start(name: &str, args: &[&str]) -> Program {
        let file = format!("examples/{name}{}", std::env::consts::EXE_SUFFIX);
        let here = std::env::current_exe().unwrap();
        let program: PathBuf = here.ancestors().map(|d| d.join(&file)).find(|p| p.is_file()).expect("build it first: cargo build -p polaris-link --examples");
        let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let (input, output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()).lines());
        Program { child, input, output }
    }

    async fn say(&mut self, line: &str) {
        self.input.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        self.input.flush().await.unwrap();
    }

    /// The next line with `part` in it.
    async fn hear(&mut self, part: &str) -> String {
        let find = async {
            while let Some(line) = self.output.next_line().await.unwrap() {
                if line.contains(part) {
                    return line;
                }
            }
            panic!("it ended before it said {part:?}")
        };
        tokio::time::timeout(Duration::from_secs(20), find).await.unwrap_or_else(|_| panic!("it did not say {part:?}"))
    }
}

#[tokio::test]
async fn a_device_that_is_removed_ends_its_program() {
    let dir = std::env::temp_dir().join(format!("polaris-link-examples-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let at = |n: &str| dir.join(n).to_str().unwrap().to_owned();
    let mut computer = Program::start("host", &[&at("computer")]);
    computer.hear("listening").await;
    computer.say("pair").await;
    let link = computer.hear("polaris://").await;
    let mut device = Program::start("remote", &[&at("device"), link.trim()]);
    let digits = |line: String| line.split(|c: char| !c.is_ascii_digit()).find(|w| w.len() == 6).map(str::to_owned).unwrap();
    assert_eq!(digits(device.hear("waiting").await), digits(computer.hear("wants to connect").await));
    computer.say("allow view").await;
    device.hear("connected to").await;

    computer.say("remove 0").await;
    device.hear("closed the connection").await;
    let ended = tokio::time::timeout(Duration::from_secs(5), device.child.wait()).await;
    assert!(ended.expect("it hangs, waiting for a line nobody types").unwrap().success());
    drop(computer);
    let _ = std::fs::remove_dir_all(&dir);
}
