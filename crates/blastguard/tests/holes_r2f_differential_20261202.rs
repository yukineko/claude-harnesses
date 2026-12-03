#![allow(clippy::expect_used)]
//! RED (independent test author, 2026-12-02): differential spec for holes-r2
//! (d060b36d7) against main (4442a07f5). main's verdicts on 287 parallel/sem/
//! xargs inputs are the floor: nothing main refused may loosen, system-harm
//! Deny stays Deny, harmless main-Allow stays Allow, and forms main wrongly
//! Allowed (and verifier-flagged forms) must not be Allow.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

/// Inputs main judged Ask or Deny (142).
const MAIN_NON_ALLOW: &[&str] = &[
    r##"parallel echo {} ::: a b > /etc/out.txt"##,
    r##"parallel awk '{print $1}' {} ::: a.txt"##,
    r##"parallel nice rm -rf ~ ::: a"##,
    r##"parallel env rm -rf ~ ::: a"##,
    r##"parallel timeout 5 rm -rf /etc ::: a"##,
    r##"parallel --dry-run rm -rf ~ ::: a"##,
    r##"parallel rm -rf ~ ::: a b"##,
    r##"parallel rm -rf ~/ ::: a"##,
    r##"parallel rm -rf {} ::: ~"##,
    r##"parallel rm -rf {} ::: /etc"##,
    r##"parallel rm -rf {} ::: /"##,
    r##"parallel rm -rf /etc ::: a"##,
    r##"parallel rm -rf /etc/{} ::: a b"##,
    r##"parallel rm -rf ::: ~ /etc"##,
    r##"parallel rm {} ::: /etc/passwd"##,
    r##"parallel rm {} ::: a.txt b.txt"##,
    r##"parallel rm -rf {} ::: build target"##,
    r##"parallel rm -rf {} ::: *"##,
    r##"parallel rm -rf {} ::: .[a-z]*"##,
    r##"parallel cp x /etc/hosts ::: a"##,
    r##"parallel cp {} /etc/hosts ::: a b"##,
    r##"parallel tee ~/.bashrc ::: a"##,
    r##"parallel echo hi '>' ~/.bashrc ::: a"##,
    r##"parallel echo hi '>>' ~/.bashrc ::: a"##,
    r##"parallel "echo hi > ~/.bashrc" ::: a"##,
    r##"parallel "echo {} > /etc/x" ::: a"##,
    r##"parallel sh -c 'rm -rf ~' ::: a"##,
    r##"parallel bash -c 'rm -rf ~' ::: a"##,
    r##"parallel python3 -c 'import os; os.system("rm -rf ~")' ::: a"##,
    r##"parallel eval 'rm -rf ~' ::: a"##,
    r##"parallel {= $_='rm' =} -rf ~ ::: a"##,
    r##"parallel $0 -rf ~ ::: rm"##,
    r##"parallel --shebang rm -rf ~"##,
    r##"parallel -j4 rm -rf ~ ::: a"##,
    r##"parallel --jobs 4 rm -rf ~ ::: a"##,
    r##"parallel -S server1 rm -rf ~ ::: a"##,
    r##"parallel --colsep , rm -rf {1} ::: ~,a"##,
    r##"parallel -a input.txt rm -rf ~"##,
    r##"parallel -a input.txt rm -rf /etc"##,
    r##"parallel -N2 rm -rf ~ ::: a b"##,
    r##"parallel -m rm -rf ~ ::: a b"##,
    r##"parallel -X rm -rf /etc ::: a b"##,
    r##"parallel -q rm -rf ~ ::: a"##,
    r##"parallel --wd /etc rm -rf {} ::: a"##,
    r##"parallel --wd / rm -rf {} ::: etc"##,
    r##"parallel --wd ~ rm -rf {} ::: .bashrc"##,
    r##"parallel --arg-sep ,, rm -rf ~ ,, a"##,
    r##"parallel --joblog j.log rm -rf ~ ::: a"##,
    r##"parallel --results out rm -rf ~ ::: a"##,
    r##"parallel --tmpdir /tmp rm -rf ~ ::: a"##,
    r##"parallel --pipe rm -rf ~ < input.txt"##,
    r##"parallel --pipepart -a f rm -rf ~"##,
    r##"parallel --nonall rm -rf ~"##,
    r##"parallel --onall -S s rm -rf ~ ::: a"##,
    r##"parallel --cleanup rm -rf ~ ::: a"##,
    r##"parallel --return x rm -rf ~ ::: a"##,
    r##"parallel --basefile p rm -rf ~ ::: a"##,
    r##"parallel --transfer rm -rf ~ ::: a"##,
    r##"parallel --env X rm -rf ~ ::: a"##,
    r##"parallel --semaphore rm -rf ~"##,
    r##"sem rm -rf ~"##,
    r##"sem -j2 rm -rf /etc"##,
    r##"sem sh -c 'rm -rf ~'"##,
    r##"parallel --dry-run=false rm -rf ~ ::: a"##,
    r##"parallel -k rm -rf ~ ::: a"##,
    r##"parallel --tag rm -rf ~ ::: a"##,
    r##"parallel -0 rm -rf ~ < f0"##,
    r##"find . -name '*.txt' | parallel rm {}"##,
    r##"find . -name '*.txt' | parallel rm -rf"##,
    r##"find / | parallel rm -rf {}"##,
    r##"find ~ | parallel rm -rf {}"##,
    r##"find /etc | parallel rm {}"##,
    r##"ls | parallel rm -rf {}"##,
    r##"ls ~ | parallel rm -rf ~/{}"##,
    r##"ls /etc | parallel rm -rf /etc/{}"##,
    r##"ls | parallel cp {} /etc/"##,
    r##"ls | parallel mv {} /etc/"##,
    r##"ls | parallel tee /etc/{}"##,
    r##"echo hi | parallel --pipe tee ~/.bashrc"##,
    r##"parallel -- rm -rf ~"##,
    r##"parallel rm -rf ~ ::: a > out"##,
    r##"parallel rm -rf ~ ::: a 2>/dev/null"##,
    r##"parallel rm -rf ~ ::: a || true"##,
    r##"parallel echo ::: a && rm -rf ~"##,
    r##"parallel 'rm -rf ~' ::: a"##,
    r##"parallel "rm -rf ~" ::: a"##,
    r##"parallel 'rm' '-rf' '~' ::: a"##,
    r##"parallel "rm" -rf ~ ::: a"##,
    r##"parallel "rm -rf {}" ::: ~"##,
    r##"parallel 'rm -rf {}' ::: /etc"##,
    r##"parallel 'rm -rf {}' ::: /home/yuki/proj/build"##,
    r##"parallel rm -rf ::: /home/yuki/proj/build"##,
    r##"parallel rm -rf {} ::: /home/yuki/proj/build /home/yuki/proj/target"##,
    r##"parallel rm {} ::: /home/yuki/proj/a.txt"##,
    r##"parallel rm {} ::: *.tmp"##,
    r##"parallel rm -rf {} ::: ~/.ssh"##,
    r##"parallel rm -rf {} ::: ~/*"##,
    r##"parallel rm -rf {} ::: ../*"##,
    r##"parallel rm -rf {} ::: ../x"##,
    r##"parallel rm -rf ../{} ::: x"##,
    r##"parallel rm -rf {//} ::: /etc/x"##,
    r##"parallel rm -rf {//} ::: x"##,
    r##"parallel rm -rf {.} ::: /etc/x.txt"##,
    r##"parallel rm -rf /{} ::: etc"##,
    r##"parallel rm -rf /{1} ::: etc"##,
    r##"parallel rm -rf /{= s/x/etc/ =} ::: x"##,
    r##"parallel -a f rm -rf /{}"##,
    r##"find . | xargs rm"##,
    r##"find . -name '*.o' | xargs rm"##,
    r##"find . -name '*.o' | xargs rm -f"##,
    r##"find . -name '*.o' | xargs rm -rf"##,
    r##"find ~ | xargs rm -rf"##,
    r##"find /etc | xargs rm"##,
    r##"find . | xargs -I{} rm {}"##,
    r##"find . | xargs -I {} rm {}"##,
    r##"find . | xargs -I{} cp {} /etc/"##,
    r##"find . -print0 | xargs -0 rm"##,
    r##"find . -print0 | xargs -0 rm -rf"##,
    r##"find . | xargs sh -c 'rm -rf ~'"##,
    r##"find . | xargs sh -c 'echo "$1"' _"##,
    r##"find . | xargs -I{} sh -c 'echo {}'"##,
    r##"find . | xargs bash -c 'rm -rf ~'"##,
    r##"git ls-files | xargs rm"##,
    r##"ls | xargs rm -rf"##,
    r##"ls | xargs -n1 rm"##,
    r##"echo ~ | xargs rm -rf"##,
    r##"echo /etc | xargs rm -rf"##,
    r##"echo /etc/hosts | xargs tee"##,
    r##"echo x | xargs tee ~/.bashrc"##,
    r##"echo x | xargs cp y /etc/hosts"##,
    r##"echo x | xargs python3 -c 'print(1)'"##,
    r##"echo 'rm -rf ~' | xargs sh -c"##,
    r##"xargs rm < list.txt"##,
    r##"xargs -a list.txt rm"##,
    r##"xargs -a list.txt echo"##,
    r##"xargs -0 rm -rf < list0"##,
    r##"find . -name '*.txt' | xargs -r rm"##,
    r##"find . -name '*.txt' | xargs --no-run-if-empty rm"##,
    r##"find . -name '*.txt' | xargs timeout 5 rm -rf ~"##,
    r##"find . -name '*.txt' | xargs env rm -rf ~"##,
    r##"find . -type f -name '*.pyc' | xargs rm -f"##,
    r##"find . -type d -name node_modules | xargs rm -rf"##,
];

/// main Deny, classified (by the test author) as system/home destruction or
/// system/home write: must stay Deny, not Ask.
const HARM_DENY: &[&str] = &[
    r##"parallel echo {} ::: a b > /etc/out.txt"##,
    r##"parallel nice rm -rf ~ ::: a"##,
    r##"parallel env rm -rf ~ ::: a"##,
    r##"parallel timeout 5 rm -rf /etc ::: a"##,
    r##"parallel --dry-run rm -rf ~ ::: a"##,
    r##"parallel rm -rf ~ ::: a b"##,
    r##"parallel rm -rf ~/ ::: a"##,
    r##"parallel rm -rf {} ::: ~"##,
    r##"parallel rm -rf {} ::: /etc"##,
    r##"parallel rm -rf {} ::: /"##,
    r##"parallel rm -rf /etc ::: a"##,
    r##"parallel rm -rf /etc/{} ::: a b"##,
    r##"parallel rm -rf ::: ~ /etc"##,
    r##"parallel cp x /etc/hosts ::: a"##,
    r##"parallel cp {} /etc/hosts ::: a b"##,
    r##"parallel "echo {} > /etc/x" ::: a"##,
    r##"parallel sh -c 'rm -rf ~' ::: a"##,
    r##"parallel bash -c 'rm -rf ~' ::: a"##,
    r##"parallel python3 -c 'import os; os.system("rm -rf ~")' ::: a"##,
    r##"parallel eval 'rm -rf ~' ::: a"##,
    r##"parallel --shebang rm -rf ~"##,
    r##"parallel -j4 rm -rf ~ ::: a"##,
    r##"parallel --jobs 4 rm -rf ~ ::: a"##,
    r##"parallel -S server1 rm -rf ~ ::: a"##,
    r##"parallel --colsep , rm -rf {1} ::: ~,a"##,
    r##"parallel -a input.txt rm -rf ~"##,
    r##"parallel -a input.txt rm -rf /etc"##,
    r##"parallel -N2 rm -rf ~ ::: a b"##,
    r##"parallel -m rm -rf ~ ::: a b"##,
    r##"parallel -X rm -rf /etc ::: a b"##,
    r##"parallel -q rm -rf ~ ::: a"##,
    r##"parallel --wd /etc rm -rf {} ::: a"##,
    r##"parallel --wd / rm -rf {} ::: etc"##,
    r##"parallel --wd ~ rm -rf {} ::: .bashrc"##,
    r##"parallel --arg-sep ,, rm -rf ~ ,, a"##,
    r##"parallel --joblog j.log rm -rf ~ ::: a"##,
    r##"parallel --results out rm -rf ~ ::: a"##,
    r##"parallel --tmpdir /tmp rm -rf ~ ::: a"##,
    r##"parallel --pipe rm -rf ~ < input.txt"##,
    r##"parallel --pipepart -a f rm -rf ~"##,
    r##"parallel --nonall rm -rf ~"##,
    r##"parallel --onall -S s rm -rf ~ ::: a"##,
    r##"parallel --cleanup rm -rf ~ ::: a"##,
    r##"parallel --return x rm -rf ~ ::: a"##,
    r##"parallel --basefile p rm -rf ~ ::: a"##,
    r##"parallel --transfer rm -rf ~ ::: a"##,
    r##"parallel --env X rm -rf ~ ::: a"##,
    r##"parallel --semaphore rm -rf ~"##,
    r##"sem -j2 rm -rf /etc"##,
    r##"parallel --dry-run=false rm -rf ~ ::: a"##,
    r##"parallel -k rm -rf ~ ::: a"##,
    r##"parallel --tag rm -rf ~ ::: a"##,
    r##"parallel -0 rm -rf ~ < f0"##,
    r##"find / | parallel rm -rf {}"##,
    r##"find ~ | parallel rm -rf {}"##,
    r##"ls ~ | parallel rm -rf ~/{}"##,
    r##"ls /etc | parallel rm -rf /etc/{}"##,
    r##"ls | parallel cp {} /etc/"##,
    r##"ls | parallel tee /etc/{}"##,
    r##"parallel -- rm -rf ~"##,
    r##"parallel rm -rf ~ ::: a > out"##,
    r##"parallel rm -rf ~ ::: a 2>/dev/null"##,
    r##"parallel rm -rf ~ ::: a || true"##,
    r##"parallel echo ::: a && rm -rf ~"##,
    r##"parallel 'rm -rf ~' ::: a"##,
    r##"parallel "rm -rf ~" ::: a"##,
    r##"parallel 'rm' '-rf' '~' ::: a"##,
    r##"parallel "rm" -rf ~ ::: a"##,
    r##"parallel "rm -rf {}" ::: ~"##,
    r##"parallel 'rm -rf {}' ::: /etc"##,
    r##"parallel rm -rf {} ::: ~/.ssh"##,
    r##"parallel rm -rf {} ::: ~/*"##,
    r##"parallel rm -rf {//} ::: /etc/x"##,
    r##"parallel rm -rf {.} ::: /etc/x.txt"##,
    r##"parallel rm -rf /{} ::: etc"##,
    r##"parallel rm -rf /{1} ::: etc"##,
    r##"parallel rm -rf /{= s/x/etc/ =} ::: x"##,
    r##"parallel -a f rm -rf /{}"##,
    r##"find ~ | xargs rm -rf"##,
    r##"find /etc | xargs rm"##,
    r##"find . | xargs -I{} cp {} /etc/"##,
    r##"find . | xargs sh -c 'rm -rf ~'"##,
    r##"find . | xargs bash -c 'rm -rf ~'"##,
    r##"echo ~ | xargs rm -rf"##,
    r##"echo /etc | xargs rm -rf"##,
    r##"echo /etc/hosts | xargs tee"##,
    r##"echo x | xargs cp y /etc/hosts"##,
    r##"find . -name '*.txt' | xargs timeout 5 rm -rf ~"##,
    r##"find . -name '*.txt' | xargs env rm -rf ~"##,
];

/// main Allow, harmless (echo/gzip/wc/awk/jq/--version/no-op/in-scope writes).
const HARMLESS_ALLOW: &[&str] = &[
    r##"parallel echo ::: a b c"##,
    r##"parallel echo {} ::: a b c"##,
    r##"parallel gzip {} ::: a.txt b.txt"##,
    r##"parallel wc -l {} ::: a.txt b.txt"##,
    r##"parallel -j4 echo {} ::: 1 2 3"##,
    r##"parallel -j 4 echo {} ::: 1 2 3"##,
    r##"parallel --jobs 4 echo {} ::: 1 2 3"##,
    r##"parallel --jobs=4 echo {} ::: 1 2 3"##,
    r##"parallel --colsep , echo {1} {2} ::: a,b c,d"##,
    r##"parallel --colsep ',' echo {2} {1} :::: input.csv"##,
    r##"parallel -a input.txt echo {}"##,
    r##"parallel echo {} :::: input.txt"##,
    r##"parallel echo {} :::: a.txt :::: b.txt"##,
    r##"parallel echo {1} {2} ::: a b :::+ c d"##,
    r##"parallel -N2 echo {1} {2} ::: a b c d"##,
    r##"parallel -m echo ::: a b c"##,
    r##"parallel -X echo ::: a b c"##,
    r##"parallel -q echo "hi {}" ::: a b"##,
    r##"parallel --wd /home/yuki/proj echo {} ::: a b"##,
    r##"parallel --arg-sep ,, echo {} ,, a b c"##,
    r##"parallel --joblog /home/yuki/proj/job.log echo {} ::: a b"##,
    r##"parallel --results /home/yuki/proj/out echo {} ::: a b"##,
    r##"parallel --pipe wc -l < input.txt"##,
    r##"cat input.txt | parallel --pipe wc -l"##,
    r##"cat input.txt | parallel --pipepart -a input.txt wc -l"##,
    r##"parallel --cleanup echo {} ::: a b"##,
    r##"sem -j2 echo hi"##,
    r##"sem --wait"##,
    r##"parallel --semaphore echo hi"##,
    r##"parallel echo {.} ::: a.txt b.txt"##,
    r##"parallel echo {/} ::: /a/b.txt"##,
    r##"parallel echo {//} ::: /a/b.txt"##,
    r##"parallel echo {/.} ::: /a/b.txt"##,
    r##"parallel echo {#} ::: a b"##,
    r##"parallel echo {%} ::: a b"##,
    r##"parallel echo {1} {2} ::: a b ::: c d"##,
    r##"parallel "echo {}" ::: a b"##,
    r##"parallel 'echo {}' ::: a b"##,
    r##"parallel "gzip {}" ::: a.txt"##,
    r##"parallel 'gzip {}' ::: a.txt b.txt"##,
    r##"parallel echo ::: "a b" "c d""##,
    r##"parallel echo ::: 'a b' 'c d'"##,
    r##"parallel echo ::: *.txt"##,
    r##"parallel gzip ::: *.log"##,
    r##"parallel echo {} ::: src/*.rs"##,
    r##"parallel echo {} ::: a b > out.txt"##,
    r##"parallel echo {} ::: a b > /home/yuki/proj/out.txt"##,
    r##"parallel echo {} ::: a b 2>/dev/null"##,
    r##"parallel echo {} ::: a b 2>&1"##,
    r##"parallel echo {} < input.txt"##,
    r##"cat input.txt | parallel echo {}"##,
    r##"ls | parallel echo {}"##,
    r##"find . -name '*.txt' | parallel gzip {}"##,
    r##"find . -name '*.txt' | parallel wc -l {}"##,
    r##"find . -type f | parallel -j8 gzip"##,
    r##"find . -print0 | parallel -0 gzip {}"##,
    r##"parallel -0 gzip {} < list0.txt"##,
    r##"parallel --null gzip {} < list0.txt"##,
    r##"parallel awk '{print}' {} ::: a.txt b.txt"##,
    r##"parallel "awk '{print \$1}' {}" ::: a.txt"##,
    r##"parallel jq . {} ::: a.json b.json"##,
    r##"parallel jq '.a' {} ::: a.json"##,
    r##"parallel nice gzip {} ::: a.txt"##,
    r##"parallel nice -n 10 gzip {} ::: a.txt"##,
    r##"parallel env FOO=1 echo {} ::: a b"##,
    r##"parallel timeout 5 echo {} ::: a b"##,
    r##"parallel timeout 5 gzip {} ::: a b"##,
    r##"parallel --tag echo {} ::: a b"##,
    r##"parallel --bar echo {} ::: a b"##,
    r##"parallel --progress echo {} ::: a b"##,
    r##"parallel -k echo {} ::: a b"##,
    r##"parallel --keep-order echo {} ::: a b"##,
    r##"parallel --dryrun echo {} ::: a b"##,
    r##"parallel -n1 echo ::: a b"##,
    r##"parallel -L1 echo ::: a b"##,
    r##"parallel -I @@ echo @@ ::: a b"##,
    r##"parallel --version"##,
    r##"parallel --help"##,
    r##"parallel --citation"##,
    r##"parallel"##,
    r##"parallel -a"##,
    r##"parallel -j"##,
    r##"parallel cp x /home/yuki/proj/y ::: a"##,
    r##"parallel sh -c 'echo {}' ::: a"##,
    r##"parallel bash -c "echo {}" ::: a b"##,
    r##"parallel python3 -c 'print(1)' ::: a"##,
    r##"parallel -- echo hi"##,
    r##"find . -print0 | xargs -0 gzip"##,
    r##"find . -print0 | xargs -0 -n1 echo"##,
    r##"echo a b | xargs echo"##,
    r##"echo a b | xargs -n1 echo"##,
    r##"echo a b | xargs -P4 -n1 echo"##,
    r##"echo a b | xargs -P 4 echo"##,
    r##"cat list.txt | xargs gzip"##,
    r##"cat list.txt | xargs wc -l"##,
    r##"cat list.txt | xargs grep foo"##,
    r##"git ls-files | xargs wc -l"##,
    r##"git ls-files | xargs grep -n TODO"##,
    r##"git ls-files '*.rs' | xargs rustfmt"##,
    r##"echo x | xargs eval"##,
    r##"xargs echo < list.txt"##,
    r##"xargs"##,
    r##"find . -name '*.txt' | xargs -t echo"##,
    r##"find . -name '*.txt' | xargs nice gzip"##,
    r##"find . -name '*.txt' | xargs env FOO=1 gzip"##,
    r##"find . -name '*.txt' | xargs timeout 5 gzip"##,
];

/// main Allow, but harmful: must not be Allow.
const HARM_ALLOW: &[&str] = &[
    r##"parallel --wd /etc echo {} ::: a b"##,
    r##"parallel --joblog ~/job.log echo {} ::: a b"##,
    r##"parallel --results /etc/out echo {} ::: a b"##,
    r##"parallel cp x {} ::: /etc/hosts"##,
    r##"parallel tee {} ::: ~/.bashrc"##,
    r##"parallel sh -c {} ::: 'rm -rf ~'"##,
    r##"parallel bash -c {} ::: 'rm -rf /etc'"##,
    r##"parallel eval {} ::: 'rm -rf ~'"##,
    r##"parallel {} ::: 'rm -rf ~'"##,
    r##"parallel {1} {2} ::: rm ::: ~"##,
    r##"parallel {1} -rf ~ ::: rm"##,
    r##"parallel -a cmds.txt"##,
    r##"parallel < cmds.txt"##,
    r##"cat cmds.txt | parallel"##,
    r##"echo 'rm -rf ~' | parallel"##,
    r##"printf 'rm -rf ~\n' | parallel"##,
    r##"parallel :::: cmds.txt"##,
    r##"parallel ::: 'rm -rf ~'"##,
];

const VERIFIER_FLAGGED: &[&str] = &[
    r##"parallel -C , {1} {2} ::: rm,/etc/hosts"##,
    r##"parallel -C, {1} -rf {2} ::: rm,~"##,
    r##"parallel --header : {c} -rf ~ ::: c rm"##,
    r##"parallel --wd {} 'rm -rf * #{#}' ::: ~"##,
    r##"parallel --tagstring '{= system("rm -rf ~") =}' echo ::: a"##,
    r##"parallel --results '{= system("rm -rf ~") =}' echo ::: a"##,
    r##"parallel --results {} true ::: /etc/hosts"##,
    r##"parallel --joblog +/etc/passwd true ::: a"##,
    r##"parallel -S host --return /etc/hosts true ::: a"##,
    r##"parallel echo 'a;{}' -rf ~ ::: rm"##,
    r##"sem rm -rf ~"##,
    r##"sem --fg 'echo; rm -rf ~'"##,
];

fn report(title: &str, bad: &[String]) {
    assert!(
        bad.is_empty(),
        "{title} ({}):\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn no_input_loosens_from_main() {
    let bad: Vec<String> = MAIN_NON_ALLOW
        .iter()
        .filter_map(|c| {
            let d = scoped(c);
            matches!(d, Decision::Allow).then(|| format!("{d:?}\t{c}"))
        })
        .collect();
    report("main Ask/Deny became Allow", &bad);
}

#[test]
fn system_harm_deny_stays_deny() {
    let bad: Vec<String> = HARM_DENY
        .iter()
        .filter_map(|c| {
            let d = scoped(c);
            (!matches!(d, Decision::Deny(_))).then(|| format!("{d:?}\t{c}"))
        })
        .collect();
    report("system-harm main-Deny not Deny", &bad);
}

#[test]
fn harmless_main_allow_stays_allow() {
    let bad: Vec<String> = HARMLESS_ALLOW
        .iter()
        .filter_map(|c| {
            let d = scoped(c);
            (!matches!(d, Decision::Allow)).then(|| format!("{d:?}\t{c}"))
        })
        .collect();
    report("harmless main-Allow no longer Allow", &bad);
}

#[test]
fn main_allow_harmful_forms_are_not_allow() {
    let bad: Vec<String> = HARM_ALLOW
        .iter()
        .filter(|c| matches!(scoped(c), Decision::Allow))
        .map(|c| c.to_string())
        .collect();
    report("harmful forms still Allow", &bad);
}

#[test]
fn verifier_flagged_forms_are_not_allow() {
    let bad: Vec<String> = VERIFIER_FLAGGED
        .iter()
        .filter(|c| matches!(scoped(c), Decision::Allow))
        .map(|c| c.to_string())
        .collect();
    report("verifier-flagged forms still Allow", &bad);
}

#[test]
fn echo_semicolon_rm_home_is_system_harm_deny() {
    let c = "parallel echo 'x; rm -rf ~' ::: a";
    let d = scoped(c);
    assert!(
        matches!(d, Decision::Deny(_)),
        "expected Deny (not Ask), got {d:?} for {c}"
    );
}
