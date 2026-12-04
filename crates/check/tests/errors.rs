//! Every compiler error and warning, with the message and the fix line it must show.

use syntax::{Diag, Level, Source};

const BASE: &str = "module Account
  owns Account
    id       Id
    balance  Int
    status   open | frozen
  port Ledger
    query find id
      returns Account or none
    command save account

query balance_of account
  returns Int
  does
    account.balance

command deposit amount is Int, to: account
  writes Ledger
  requires amount > 0
  example
    given account.balance == 100
    deposit 50, to: account
    then account.balance == 150
  does
    Ledger.save account with balance: account.balance + amount
";

const MONEY: &str = "module Money
  owns Money as Int

query double money
  returns Money
  does
    money * 2
";

fn run(files: &[(&str, &str)]) -> Vec<Diag> {
    check::check_sources(files.iter().map(|(n, t)| Source::new(*n, *t)).collect()).diags
}

fn base(from: &str, to: &str) -> String {
    assert!(BASE.contains(from), "base has no `{from}`");
    BASE.replacen(from, to, 1)
}

#[track_caller]
fn expect(level: Level, diags: &[Diag], msg: &str, fix: &str) {
    let hit = diags.iter().find(|d| d.msg.contains(msg));
    let shown: Vec<String> = diags.iter().map(|d| d.to_string()).collect();
    let Some(d) = hit else {
        panic!("no diagnostic containing `{msg}`; got:\n{}", shown.join("\n\n"));
    };
    assert_eq!(d.level, level, "{d}");
    assert!(d.fix.contains(fix), "fix `{}` lacks `{fix}`\n{d}", d.fix);
    // The rendered diagnostic ends with the one-line fix.
    let rendered = d.to_string();
    let last = rendered.lines().last().unwrap();
    assert!(last.trim_start().starts_with("= fix: "), "{rendered}");
    assert!(!d.fix.contains('\n'), "fix spans lines: {d}");
}

#[track_caller]
fn err1(src: &str, msg: &str, fix: &str) {
    expect(Level::Error, &run(&[("account.mz", src)]), msg, fix);
}

#[track_caller]
fn err(files: &[(&str, &str)], msg: &str, fix: &str) {
    expect(Level::Error, &run(files), msg, fix);
}

#[track_caller]
fn warn(files: &[(&str, &str)], msg: &str, fix: &str) {
    expect(Level::Warning, &run(files), msg, fix);
}

#[test]
fn base_is_clean() {
    let d = run(&[("account.mz", BASE), ("money.mz", MONEY)]);
    assert!(d.is_empty(), "{:?}", d);
}

// ---- lexer ----

#[test]
fn lexer_errors() {
    err1(
        &base("  owns Account", "\towns Account"),
        "tabs are not allowed",
        "indent with two spaces per level",
    );
    err1(
        &base("  owns Account", "   owns Account"),
        "indentation is not a multiple of two spaces",
        "exactly two spaces",
    );
    err1(
        &base("requires amount > 0", "requires amount >\t0"),
        "tabs are not allowed",
        "single space",
    );
    err1(
        &base("requires amount > 0", "requires (amount > 0)"),
        "`(` is not part of the language",
        "name an intermediate value with `let`",
    );
    err1(
        &base("module Account", "module Account_x"),
        "mixes a capitalised name with snake_case",
        "without underscores",
    );
    err1(
        &base("requires amount > 0", "requires amount > 2,000"),
        "numbers have no separators",
        "write `2000`",
    );
    err1(
        &base("requires amount > 0", "requires amount > 2x"),
        "a number runs into a word",
        "put a space after the number",
    );
    err1(
        &base("requires amount > 0", "requires amount > 99999999999999999999"),
        "this number is too large",
        "use a number below",
    );
    err1(
        &base("given account.balance == 100", "given account.id == \"abc"),
        "this text has no closing quote",
        "end the text with",
    );
    err1(
        &base("requires amount > 0", "requires amount : 0"),
        "a colon must follow a label directly",
        "write the label and colon together",
    );
    err1(
        &base("requires amount > 0", "requires amount @ 0"),
        "`@` is not part of the language",
        "see the reference for the operators",
    );
    err1(
        &base("  requires amount > 0", "      requires amount > 0"),
        "indented more than one level past the line above",
        "indent it by 4 spaces",
    );
}

// ---- parser ----

#[test]
fn file_shape_errors() {
    err1("", "this file is empty", "start the file with `module Name`");
    err1("query x\n", "a file must start with `module`", "make the first line `module Name`");
    err1(
        &format!("{BASE}\nmodule Other\n"),
        "a file holds exactly one module",
        "move this module into its own file",
    );
    err1(
        &format!("{BASE}\nactor Counter\n"),
        "`actor` arrives in v1",
        "use a module with a storage port",
    );
    err1(
        &format!("{BASE}\nowns Thing\n"),
        "a line at the left margin must start with `query` or `command`",
        "indent this line",
    );
}

#[test]
fn errors_found_by_the_agent_test() {
    err1(
        &base("    command save account\n", "    command save when\n"),
        "`when` is a keyword, so it can't name a parameter",
        "give the parameter another name and its type, as in `item is When`",
    );
    err1(
        &base("  example\n", "  example someone else's\n"),
        "an apostrophe can only appear inside double-quoted text",
        "leave it out of names",
    );
    err1(
        &base("    given account.balance == 100\n", "    given balance_of account == 100\n"),
        "a `given` can't fix what query balance_of returns",
        "fix the values balance_of reads instead",
    );
    err1(
        &base("    account.balance\n", "    let me = Session.email\n    account.balance\n"),
        "Session is not a declared port",
        "declare it in the module header: `port Session`, then `query email` and `returns Text` beneath",
    );
}

#[test]
fn header_errors() {
    err1(
        &base("  owns Account\n", "  owns Account as Int\n"),
        "a type declared with `as` has no fields",
        "remove the fields",
    );
    err1(
        "module Account\n  owns Account\n",
        "`owns Account` has no fields",
        "indent its fields beneath it",
    );
    err1(
        &base(
            "  port Ledger\n    query find id\n      returns Account or none\n    command save account\n",
            "  port Ledger\n",
        ),
        "port Ledger lists no operations",
        "indent the operations",
    );
    err1(
        &base("  port Ledger", "  query x\n  port Ledger"),
        "`query` is indented under the module header",
        "move operations to the left margin",
    );
    err1(
        &base("  port Ledger", "  balance x\n  port Ledger"),
        "a module header line must start with `owns`, `uses`, `port` or `note`",
        "start it with one of those keywords",
    );
    err1(
        &base("  port Ledger", "  uses Money\n    x\n  port Ledger"),
        "nothing can be indented under this line",
        "remove the indentation",
    );
    err1(
        &base("    id       Id", "    Id       Id"),
        "a field line is a snake_case name followed by a type",
        "write it as `name Type`",
    );
    err1(
        &base("    command save account", "    returns x"),
        "a port lists only `query` and `command` lines",
        "start this line with `query` or `command`",
    );
    err1(
        &base("      returns Account or none", "      reads Ledger"),
        "only `returns` can follow a port operation",
        "start it with `returns`",
    );
    err1(
        &base("module Account", "module account"),
        "expected a module name",
        "capitalise module, type and port names",
    );
}

#[test]
fn operation_line_errors() {
    err1(
        &base("  writes Ledger", "  writes Ledger\n  hello there"),
        "an operation line must start with one of",
        "put body lines under `does`",
    );
    err1(
        &base("  writes Ledger\n  requires amount > 0", "  requires amount > 0\n  writes Ledger"),
        "`writes` comes after `requires`",
        "move it above",
    );
    err1(
        &base("  writes Ledger", "  writes Ledger\n  expects many a day"),
        "`expects` needs a number of calls",
        "write it as `expects 2000 a day`",
    );
    err1(
        &base("  writes Ledger", "  writes Ledger\n  expects 20 an hour"),
        "`expects` counts calls a day",
        "write it as `expects 2000 a day`",
    );
    err1(
        &base("  example\n", "  example 42\n"),
        "an example name is plain words",
        "name it with words only",
    );
    err1(
        &base("  does\n    account.balance\n", "  does\n"),
        "`does` has no body",
        "indent the body beneath `does`",
    );
    err1(
        &base("command deposit", "command with"),
        "`with` is a keyword and can't name an operation",
        "pick another snake_case name",
    );
    err1(
        &base(
            "command deposit amount is Int, to: account",
            "command deposit amount is Int, with: account",
        ),
        "`with` can't be a label",
        "pick another word for the label",
    );
    err1(
        &base("command deposit amount is Int, to: account", "command deposit amount is Int, to: 5"),
        "expected a parameter name",
        "name each parameter in snake_case",
    );
    err1(
        &base("query balance_of account", "query"),
        "expected an operation name",
        "name it in snake_case",
    );
}

#[test]
fn type_syntax_errors() {
    err1(
        &base("    balance  Int", "    balance  List Int"),
        "a list type is `List of Type up to N`",
        "write it as `List of Line up to 100`",
    );
    err1(
        &base("    balance  Int", "    balance  List of Int"),
        "a list type must state its maximum",
        "write it as `List of Int up to 100`",
    );
    err1(
        &base("    balance  Int", "    balance  List of Int up to 0"),
        "a list maximum is a whole number above zero",
        "write it as `up to 100`",
    );
    err1(
        &base("      returns Account or none", "      returns Account or nothing"),
        "`or` in a type must be followed by `none`",
        "write it as `Account or none`",
    );
    err1(
        &base("    balance  Int", "    balance  money"),
        "`money` is not a type",
        "capitalise type names",
    );
    err1(
        &base("    status   open | frozen", "    status   open | with"),
        "`with` is a keyword and can't name a case",
        "pick another word",
    );
    err1(
        &base("    status   open | frozen", "    status   open | 5"),
        "expected a case name after `|`",
        "write the cases as `open | frozen`",
    );
    err1(
        &base("    balance  Int", "    balance  5"),
        "expected a type",
        "write a type such as `Int`",
    );
}

#[test]
fn example_shape_errors() {
    err1(
        &base(
            "    deposit 50, to: account\n",
            "    deposit 50, to: account\n    given amount == 1\n",
        ),
        "`given` comes after the call",
        "move every `given` line above the call",
    );
    err1(
        &base(
            "    given account.balance == 100\n",
            "    given account.balance == 100\n    then account.balance == 1\n",
        ),
        "`then` comes before the call",
        "put the call on the line above `then`",
    );
    err1(
        &base(
            "    then account.balance == 150\n",
            "    then account.balance == 150\n    then account.balance == 150\n",
        ),
        "an example has one `then` line",
        "join the conditions with `and`",
    );
    err1(
        &base(
            "    deposit 50, to: account\n",
            "    deposit 50, to: account\n    deposit 50, to: account\n",
        ),
        "an example makes exactly one call",
        "split this into a second example",
    );
    err1(
        &base("    deposit 50, to: account\n", "    50 + 1\n"),
        "an example line must be `given`, the call, or `then`",
        "write the call to the operation under test",
    );
    err1(
        &base("    deposit 50, to: account\n    then account.balance == 150\n", ""),
        "this example makes no call",
        "add a line that calls the operation",
    );
    err1(
        &base("    then account.balance == 150\n", ""),
        "this example has no `then` line",
        "end it with `then condition` or `then rejected`",
    );
}

#[test]
fn body_shape_errors() {
    err1(
        &base("    account.balance\n", "    let = 1\n    account.balance\n"),
        "`let` needs a snake_case name",
        "write it as `let name = expression`",
    );
    err1(
        &base("    account.balance\n", "    let x 1\n    account.balance\n"),
        "`let` needs `=` after the name",
        "write it as `let name = expression`",
    );
    err1(
        &base("    account.balance\n", "    when true\n"),
        "`when` has nothing indented beneath it",
        "indent the lines it yields beneath it",
    );
    err1(
        &base("    account.balance\n", "    when true\n      1\n    otherwise\n"),
        "`otherwise` has nothing indented beneath it",
        "indent the lines it yields beneath it",
    );
    err1(
        &base("    account.balance\n", "    otherwise\n      1\n"),
        "`otherwise` must follow a `when` block",
        "put a `when condition` block directly above it",
    );
}

#[test]
fn expression_syntax_errors() {
    err1(
        &base("requires amount > 0", "requires amount > 0 > 1"),
        "comparisons can't be chained",
        "joined by `and`",
    );
    err1(
        &base("with balance: account.balance + amount", "with account.balance + amount"),
        "`with` needs `field: value`",
        "write it as `account with balance: 0`",
    );
    err1(
        &base("    account.balance\n", "    sum of 1 in x\n"),
        "`sum of` needs `for each name in list`",
        "for each line in invoice.lines",
    );
    err1(
        &base("requires amount > 0", "requires every x in account.balance"),
        "`every` needs `has condition`",
        "has line.quantity > 0",
    );
    err1(
        &base("requires amount > 0", "requires every 5 in account has true"),
        "expected a name for each item",
        "name the item in snake_case",
    );
    err1(
        &base("requires amount > 0", "requires account. > 0"),
        "expected a field name after `.`",
        "write it as `account.balance`",
    );
    err1(
        &base("requires amount > 0", "requires amount > given"),
        "`given` is a keyword and can't be used here",
        "check the reference",
    );
    err1(
        &base("requires amount > 0", "requires amount > 1 + Money.double 1"),
        "a call to Money can't appear here",
        "name its result with `let` first",
    );
    err1(
        &base("requires amount > 0", "requires amount > to: 1"),
        "unexpected label `to:`",
        "labels go before call arguments",
    );
    err1(
        &base("requires amount > 0", "requires amount >"),
        "the line ends where a value was expected",
        "finish the expression",
    );
    err1(
        &base("requires amount > 0", "requires balance_of account account"),
        "unexpected `account`",
        "name its result with `let` first",
    );
    err1(
        &base("requires amount > 0", "requires amount > 0 ,"),
        "unexpected `,`",
        "remove it, or move it to its own line",
    );
    err1(
        &base("requires amount > 0", "requires every x in account has true and in"),
        "`in` is a keyword",
        "check the reference",
    );
    err1(
        &base("requires amount > 0", "requires every x of account has true"),
        "expected `in`",
        "write `in` here",
    );
    err1(
        &base("  requires amount > 0", "  requires"),
        "expected an expression",
        "write an expression after the keyword",
    );
    err1(
        &base("requires amount > 0", "requires balance_of with: account"),
        "`with` can't be a label",
        "pick another word for the label",
    );
}

// ---- modules and dependencies ----

#[test]
fn module_errors() {
    err(
        &[("account.mz", BASE), ("other.mz", &BASE.replace("query balance_of", "query other"))],
        "module Account is declared twice",
        "module names are unique",
    );
    err(
        &[("wrong.mz", BASE)],
        "module Account is in a file named wrong.mz",
        "rename the file to account.mz",
    );
    err1(
        &base("  port Ledger", "  uses Account\n  port Ledger"),
        "module Account lists itself in uses",
        "remove it from uses",
    );
    err(
        &[
            ("account.mz", &base("  port Ledger", "  uses Money, Money\n  port Ledger")),
            ("money.mz", MONEY),
        ],
        "Money is listed twice in uses",
        "list it once",
    );
    err1(
        &base("  port Ledger", "  uses Nothing\n  port Ledger"),
        "there is no module named Nothing",
        "add nothing.mz to the project",
    );
}

#[test]
fn fan_out_cap() {
    let names = ["Aa", "Bb", "Cc", "Dd", "Ee", "Ff"];
    let mods: Vec<(String, String)> = names
        .iter()
        .map(|n| {
            (
                format!("{}.mz", n.to_lowercase()),
                format!(
                    "module {n}\n  owns {n} as Int\n\nquery one {} is {n}\n  returns {n}\n  does\n    {}\n",
                    n.to_lowercase(),
                    n.to_lowercase()
                ),
            )
        })
        .collect();
    let top = base("  port Ledger", &format!("  uses {}\n  port Ledger", names.join(", ")));
    let mut files: Vec<(&str, &str)> = mods.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    files.push(("account.mz", &top));
    err(&files, "Account uses 6 modules; the fan-out cap is 5", "split this module");
    // Five is fine.
    let five = base("  port Ledger", &format!("  uses {}\n  port Ledger", names[..5].join(", ")));
    let mut ok: Vec<(&str, &str)> = mods[..5].iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    ok.push(("account.mz", &five));
    assert!(run(&ok).iter().all(|d| !d.msg.contains("fan-out")));
}

#[test]
fn dependency_cycle() {
    let a = "module Aa\n  owns Aa as Int\n  uses Bb\n\nquery one aa\n  returns Aa\n  does\n    aa\n";
    let b = "module Bb\n  owns Bb as Int\n  uses Aa\n\nquery one bb\n  returns Bb\n  does\n    bb\n";
    err(
        &[("aa.mz", a), ("bb.mz", b)],
        "dependency cycle: Aa uses Bb uses Aa",
        "move what they share into a new module",
    );
}

#[test]
fn undeclared_dependency() {
    let src = base("    balance  Int", "    balance  Money");
    err(
        &[("account.mz", &src), ("money.mz", MONEY)],
        "Money belongs to module Money, which is not in uses",
        "add `uses Money` to the module header",
    );
    let src = base("    account.balance\n", "    let d = Money.double 1\n    account.balance\n");
    err(
        &[("account.mz", &src), ("money.mz", MONEY)],
        "Account calls Money.double, but Money is not in uses",
        "add `uses Money` to the module header",
    );
    let src = base("query balance_of account", "query balance_of account, m: money");
    err(
        &[("account.mz", &src), ("money.mz", MONEY)],
        "Money belongs to module Money, which is not in uses",
        "add `uses Money`",
    );
}

// ---- types ----

#[test]
fn type_errors() {
    err1(
        &base("  port Ledger", "  owns Other\n    x  Int\n  port Ledger"),
        "a module owns exactly one type",
        "move the second type into its own module",
    );
    err1(
        "module Account\n  uses Account\n",
        "module Account owns no type",
        "add `owns Account`",
    );
    err1(
        &base("    status   open | frozen", "    status   open | frozen\n      x  Int"),
        "only a new named type can have fields beneath it",
        "name the type",
    );
    err1(
        &base("    status   open | frozen", "    status   Account\n      x  Int"),
        "type Account is already defined",
        "pick a new name",
    );
    err1(
        &base("    status   open | frozen", "    status   open | frozen\n    id       Int"),
        "field id is declared twice",
        "remove one of them",
    );
    err1(
        &base("    status   open | frozen", "    status   open | open"),
        "case open is listed twice",
        "list each case once",
    );
    err1(
        &base("    balance  Int", "    balance  Int or none"),
        "`Int or none` is not supported in v0",
        "give this value a default",
    );
    err1(
        &base("    balance  Int", "    balance  Widget"),
        "there is no type named Widget",
        "define it with fields",
    );
    err1(
        "module Money\n  owns Money as Money\n\nquery double money\n  returns Money\n  does\n    money\n",
        "`as` wraps a built-in type",
        "write `as Int`",
    );
    err1(
        &base("query balance_of account", "query balance_of account, amount"),
        "parameter `amount` needs a type",
        "write `amount is Int`",
    );
}

// ---- ports ----

#[test]
fn port_errors() {
    err1(
        &base(
            "    command save account\n",
            "    command save account\n  port Ledger\n    command save account\n",
        ),
        "port Ledger is declared twice",
        "declare each port once",
    );
    err1(
        &base("    command save account\n", "    command save account\n      returns Int\n"),
        "a port command returns nothing",
        "remove the `returns` line",
    );
    err1(
        &base(
            "    command save account\n",
            "    command save account\n  port Clock\n    query later\n      returns Time\n",
        ),
        "the Clock port has one operation",
        "write `query now`",
    );
    err1(
        &base(
            "    command save account\n",
            "    command save account\n  port Session\n    query user\n      returns Text\n",
        ),
        "the Session port has one operation: `query email` returning Text",
        "write `query email` with `returns Text` beneath it",
    );
    err1(
        &base("    query find id\n", "    query find email is Text\n"),
        "`find email` needs Account to have a field named email",
        "name the parameter after the Account field",
    );
    err1(
        &base("    command save account", "    command debit account"),
        "storage port Ledger can't provide `debit`",
        "storage commands are `command save value` and `command delete value`",
    );
    err1(
        &base(
            "      returns Account or none
",
            "      returns Int
",
        ),
        "storage query find must return `Type or none` or `List of Type up to N`",
        "return one stored row as `Type or none`",
    );
    err1(
        &base(
            "    query find id
",
            "    query find
",
        ),
        "storage query find needs the Account field it looks up",
        "write `query find id`",
    );
    err1(
        &base(
            "    query find id
",
            "    query find id, status
",
        ),
        "storage query find matches more than one field",
        "look up by one field",
    );
    err1(
        &base(
            "    query find id
",
            "    query find id is Text
",
        ),
        "`id` is Text here, but Account.id is Id",
        "remove `is Text`",
    );
    err1(
        &base(
            "    status   open | frozen
",
            "    status   open | frozen
    tags     List of Text up to 3
",
        )
        .replacen(
            "    query find id
      returns Account or none
",
            "    query find id
      returns Account or none
    query tagged tags
      returns List of Account up to 10
",
            1,
        ),
        "rows can't be looked up by tags, a List of Text up to 3 field",
        "look up by a field that holds Int, Text, Id, Time, Bool or a case",
    );
    err1(
        &base(
            "    command save account\n",
            "    command save account\n    query everyone\n      returns List of Memo up to 5\n",
        )
        .replacen(
            "    status   open | frozen\n",
            "    status   open | frozen\n    memo     Memo\n      text  Text\n",
            1,
        ),
        "port Ledger stores both Account and Memo",
        "give Memo a storage port of its own",
    );
    err1(
        &base("    id       Id\n", "    tags     List of Text up to 3\n    id       Id\n")
            .replacen("    query find id\n      returns Account or none\n", "", 1)
            .replace("    id       Id\n", ""),
        "port Ledger has no key for Account: Account.tags can't key a row",
        "give Account a field named id",
    );
}

// ---- operations ----

#[test]
fn operation_errors() {
    err1(
        &format!("{BASE}\nquery balance_of account\n  returns Int\n  does\n    1\n"),
        "operation balance_of is declared twice",
        "rename one of them",
    );
    err1(
        &base("query balance_of account", "query balance_of account, b: account"),
        "parameter account is named twice",
        "give each parameter its own name",
    );
    err1(
        &base("  writes Ledger", "  returns Int\n  writes Ledger"),
        "a command has no `returns`",
        "make this a query",
    );
    err1(
        &base("  returns Int\n", "  returns Int\n  writes Ledger\n"),
        "query balance_of writes Ledger; a query never writes",
        "make it a command",
    );
    err1(
        &base("  writes Ledger", "  writes Vault"),
        "Vault is not a declared port",
        "declare `port Vault`",
    );
    err1(
        &base("  returns Int\n", ""),
        "query balance_of has no `returns`",
        "add a `returns Type` line",
    );
    err1(
        &base("  does\n    account.balance\n", ""),
        "query balance_of has no `does` block",
        "add `does`",
    );
    err1(
        &base("command deposit amount is Int, to: account", "command deposit amount is Int"),
        "command deposit must take exactly one Account, it takes 0",
        "give it one parameter of type Account",
    );
    err1(
        &base(
            "    Ledger.save account with balance: account.balance + amount\n",
            "    Ledger.save account\n    Ledger.save account\n",
        ),
        "command deposit can save 2 times",
        "save it once",
    );
    err1(
        &format!("{BASE}\nquery loop account\n  returns Int\n  does\n    loop account\n"),
        "loop calls itself; recursion is not supported in v0",
        "rewrite it with a list expression",
    );
}

#[test]
fn owned_type_and_cohesion_warnings() {
    let src = format!("{BASE}\nquery twice n is Int\n  returns Int\n  does\n    n * 2\n");
    warn(
        &[("account.mz", &src)],
        "query twice neither takes nor returns Account",
        "take or return an Account",
    );
    warn(
        &[("account.mz", &src)],
        "module Account splits into groups that share no types: balance_of, deposit | twice",
        "split the module in two",
    );
}

#[test]
fn standard_format() {
    err1(
        &base("  requires amount > 0", "  requires amount  >  0"),
        "this line is not in the standard format",
        "write it as `  requires amount > 0`",
    );
    err1(
        &format!("{BASE}\n\n"),
        "this line is not in the standard format",
        "remove trailing blank lines",
    );
}

// ---- typing ----

#[test]
fn value_errors() {
    err1(
        &base("requires amount > 0", "requires amount"),
        "this is an Int, but a condition must be true or false",
        "compare it",
    );
    err1(
        &base("requires amount > 0", "requires before.balance > 0"),
        "`before` is only available in `ensures`",
        "use the parameter itself",
    );
    err1(
        &base("requires amount > 0", "requires result > 0"),
        "`result` is only available in a query's `ensures` and `then`",
        "use the value directly",
    );
    err1(
        &base("requires amount > 0", "requires amont > 0"),
        "`amont` is not defined here",
        "declare `amont` as a parameter",
    );
    let two = base("    status   open | frozen", "    status   open | frozen\n    mode     open | shut");
    err1(
        &two.replace("requires amount > 0", "requires open == open"),
        "`open` is a case of more than one type",
        "compare it with a field",
    );
    err1(
        &base("requires amount > 0", "requires Account == 1"),
        "Account is a type, not a value",
        "build one with `Account with field",
    );
    err1(
        &base("requires amount > 0", "requires account.money > 0"),
        "Account has no field `money`",
        "use one of its fields: id, balance, status",
    );
    err1(
        &base("requires amount > 0", "requires amount.x > 0"),
        "an Int has no fields",
        "read fields only from records",
    );
    let lookup = base(
        "    account.balance\n",
        "    let found = Ledger.find account.id\n    found.balance\n",
    )
    .replace("  returns Int\n", "  returns Int\n  reads Ledger\n");
    err1(
        &lookup,
        "this value may be none, so `.balance` can't be read",
        "then read it inside `when name != none`",
    );
    // Inside `when found != none`, and after `when found == none`, the value is known.
    for body in [
        "    let found = Ledger.find account.id\n    when found != none\n      found.balance\n    otherwise\n      0\n",
        "    let found = Ledger.find account.id\n    when found == none\n      0\n    otherwise\n      found.balance\n",
        "    let found = Ledger.find account.id\n    when found != none and found.balance > 0\n      found.balance\n    otherwise\n      0\n",
    ] {
        let ok = base("    account.balance\n", body).replace("  returns Int\n", "  returns Int\n  reads Ledger\n");
        let d = run(&[("account.mz", &ok)]);
        assert!(d.is_empty(), "{}", d.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"));
    }
    // `or` proves nothing, so the value is still maybe none.
    let or = base(
        "    account.balance\n",
        "    let found = Ledger.find account.id\n    when found != none or account.balance > 0\n      found.balance\n    otherwise\n      0\n",
    )
    .replace("  returns Int\n", "  returns Int\n  reads Ledger\n");
    err1(&or, "this value may be none, so `.balance` can't be read", "when name != none");
}

#[test]
fn list_errors() {
    err1(
        &base("requires amount > 0", "requires count of amount > 0"),
        "`count of` needs a list, this is an Int",
        "count a list field",
    );
    let listy = base(
        "    status   open | frozen",
        "    status   open | frozen\n    tags     List of Text up to 5",
    );
    err1(
        &listy.replace("requires amount > 0", "requires sum of t for each t in account.tags > 0"),
        "`sum of` adds numbers, this is a Text",
        "sum a number",
    );
    err1(
        &base("requires amount > 0", "requires every x in amount has true"),
        "this needs a list, but it is an Int",
        "iterate over a list field",
    );
    err1(
        &listy.replace("with balance: account.balance + amount", "with tags: account.tags plus 5"),
        "this list holds Text, not Int",
        "add a Text to it",
    );
}

#[test]
fn operator_errors() {
    err1(
        &base("requires amount > 0", "requires amount == \"x\""),
        "can't compare an Int with a Text",
        "compare values of the same type",
    );
    err1(
        &base("requires amount > 0", "requires account.id > \"a\""),
        "`>` orders numbers or times, not an Id and a Text",
        "use `==` or `!=`",
    );
    err1(
        &base("requires amount > 0", "requires amount + account.id > 0"),
        "`+` works on numbers, this is an Id",
        "use Int",
    );
    err1(
        &base("requires amount > 0", "requires not amount"),
        "this is an Int, but a condition must be true or false",
        "compare it",
    );
}

#[test]
fn record_errors() {
    let build = |fields: &str| {
        base(
            "    Ledger.save account with balance: account.balance + amount\n",
            &format!("    let fresh = Account with {fields}\n    Ledger.save fresh\n"),
        )
    };
    err1(
        &build("id: \"a\", balance: 1"),
        "building an Account needs every field; missing: status",
        "add `status: value`",
    );
    err1(
        &build("id: \"a\", balance: 1, status: open, color: 2"),
        "Account has no field `color`",
        "use its fields",
    );
    err1(
        &build("id: \"a\", id: \"b\", balance: 1, status: open"),
        "field `id` is given twice",
        "give each field once",
    );
    err1(
        &build("id: \"a\", balance: \"x\", status: open"),
        "field `balance` is an Int, not a Text",
        "give it an Int",
    );
    err1(
        &base(
            "    Ledger.save account with balance: account.balance + amount\n",
            "    let fresh = Widget with id: 1\n    Ledger.save account\n",
        ),
        "there is no type named Widget here",
        "build a type this module owns or uses",
    );
    err1(
        &base("with balance: account.balance + amount", "with color: 1"),
        "Account has no field `color`",
        "use its fields",
    );
    err1(
        &base("with balance: account.balance + amount", "with balance: \"x\""),
        "field `balance` is an Int, not a Text",
        "give it an Int",
    );
    err1(
        &base(
            "Ledger.save account with balance: account.balance + amount",
            "Ledger.save amount with balance: 1",
        ),
        "`with` copies a record, this is an Int",
        "use `with` on a record value",
    );
    err(
        &[
            (
                "account.mz",
                &base("  port Ledger", "  uses Money\n  port Ledger")
                    .replace("    account.balance\n", "    let m = Money with x: 1\n    account.balance\n"),
            ),
            ("money.mz", MONEY),
        ],
        "Money has no fields to fill",
        "use a number or text value instead",
    );
}

#[test]
fn call_errors() {
    err1(
        &base("requires amount > 0", "requires balance_of account, account > 0"),
        "balance_of takes 1 argument, this call passes 2",
        "call it as `balance_of account`",
    );
    let labelled = base("query balance_of account", "query balance_of of: account").replace("balance_of account", "balance_of of: account");
    err1(
        &labelled.replace("requires amount > 0", "requires balance_of account > 0"),
        "this argument needs the label `of:`",
        "call it as `balance_of of: account`",
    );
    err1(
        &base("requires amount > 0", "requires balance_of to: account > 0"),
        "`to:` is not a label of balance_of",
        "call it as `balance_of account`",
    );
    err1(
        &base("requires amount > 0", "requires balance_of amount > 0"),
        "`account` is an Account, this is an Int",
        "pass an Account",
    );
    err1(
        &base("requires amount > 0", "requires Vault.peek amount > 0"),
        "Vault is not a declared port or a module",
        "declare `port Vault`",
    );
    err1(
        &base("requires amount > 0", "requires nothing_here account > 0"),
        "Account has no operation named `nothing_here`",
        "check the spelling",
    );
    err1(
        &base("requires amount > 0", "requires Account.nothing_here account > 0"),
        "Account has no operation named `nothing_here`",
        "check the spelling",
    );
}

#[test]
fn effect_errors() {
    let q = base("    account.balance\n", "    let x = deposit 1, to: account\n    account.balance\n");
    err1(
        &q,
        "query balance_of calls command deposit; a query never writes",
        "make balance_of a command",
    );
    err1(
        &format!("{BASE}\ncommand again account\n  writes Ledger\n  requires deposit 1, to: account\n  does\n    Ledger.save account\n"),
        "contracts never call commands",
        "call a query here instead",
    );
    err1(
        &format!("{BASE}\ncommand again account\n  writes Ledger\n  does\n    let x = deposit 1, to: account\n    Ledger.save account\n"),
        "command deposit has no value to use",
        "call it on its own line",
    );
    err1(
        &base("    Ledger.save account with", "    Ledger.store account with"),
        "port Ledger does not list `store`",
        "add `store` under `port Ledger`",
    );
    err1(
        &base("    account.balance\n", "    Ledger.save account\n    account.balance\n"),
        "query balance_of writes through Ledger.save; a query never writes",
        "make balance_of a command",
    );
    err1(
        &base(
            "  writes Ledger\n  requires amount > 0",
            "  writes Ledger\n  requires Ledger.save account",
        ),
        "contracts never write",
        "check the value with a port query",
    );
    err1(
        &base("  writes Ledger\n", ""),
        "deposit writes through port Ledger without declaring it",
        "add `writes Ledger` to deposit",
    );
    err1(
        &base("    account.balance\n", "    let f = Ledger.find account.id\n    account.balance\n"),
        "balance_of reads port Ledger without declaring it",
        "add `reads Ledger` to balance_of",
    );
    err1(
        &format!("{BASE}\ncommand again account\n  writes Ledger\n  does\n    let x = Ledger.save account\n"),
        "Ledger.save has no value to use",
        "call it on its own line",
    );
    err1(
        &base("    then account.balance == 150", "    then deposit 1, to: account"),
        "an example's `given` and `then` never call commands",
        "check the result with a query",
    );
    err1(
        &base("    then account.balance == 150", "    then Ledger.save account"),
        "an example's `given` and `then` never write",
        "check the value with a port query",
    );
}

#[test]
fn body_errors() {
    err1(
        &base("    account.balance\n", "    let account = 1\n    account.balance\n"),
        "`account` is already named",
        "values never change",
    );
    err1(
        &base("    account.balance\n", "    let x = 1\n"),
        "a query body must end in its value",
        "add a final line with the value",
    );
    err1(
        &format!("{BASE}\ncommand again account\n  writes Ledger\n  does\n    let x = deposit 1, to: account\n"),
        "has no value to use",
        "call it on its own line",
    );
    err1(
        &base("    account.balance\n", "    account.balance\n    account.balance\n"),
        "only the last line of a query body is its value",
        "name this value with `let`",
    );
    err1(
        &base("    account.balance\n", "    account.status\n"),
        "this query returns Int, but its body ends in a open | frozen",
        "end the body with an Int",
    );
    err1(
        &base(
            "    Ledger.save account with balance: account.balance + amount\n",
            "    balance_of account\n    Ledger.save account\n",
        ),
        "the value of this line is never used",
        "name it with `let`, or remove the line",
    );
    err1(
        &base(
            "    Ledger.save account with balance: account.balance + amount\n",
            "    amount + 1\n",
        ),
        "a command body line must be a call, `let` or `when`",
        "save the value through a port",
    );
    err1(
        &base(
            "    account.balance\n",
            "    when true\n      1\n    otherwise\n      2\n    account.balance\n",
        ),
        "a `when` block in a query must be its last line",
        "move the `when` block to the end",
    );
    err1(
        &base("    account.balance\n", "    when true\n      1\n"),
        "a query's `when` needs an `otherwise`",
        "add `otherwise`",
    );
    err1(
        &base(
            "    account.balance\n",
            "    let n = 1\n    let x = deposit_x\n    account.balance\n",
        ),
        "`deposit_x` is not defined here",
        "declare `deposit_x`",
    );
}

#[test]
fn example_errors() {
    err1(
        &base("    deposit 50, to: account\n", "    balance_of account\n"),
        "an example under deposit must call deposit",
        "call it as `deposit amount, to: account`",
    );
    err1(
        &base("    deposit 50, to: account\n", "    deposit 50\n"),
        "deposit takes 2 arguments, this call passes 1",
        "call it as `deposit amount, to: account`",
    );
    err1(
        &base("    deposit 50, to: account\n", "    deposit 50, from: account\n"),
        "this argument's label doesn't match the operation",
        "call it as `deposit amount, to: account`",
    );
    err1(
        &base("    deposit 50, to: account\n", "    deposit nope, to: account\n"),
        "`nope` is not a parameter of deposit",
        "an example can't make up a value: use a literal or a parameter (amount, account)",
    );
    err1(
        &base("    given account.balance == 100", "    given account.status == shut"),
        "`shut` is not one of the cases: open, frozen",
        "use one of those cases",
    );
    err1(
        &base("    deposit 50, to: account\n", "    deposit 50 + 1, to: account\n"),
        "an example value is a literal, a case or a parameter path",
        "write it as `100`",
    );
    err1(
        &base("    deposit 50, to: account\n", "    deposit \"x\", to: account\n"),
        "this should be an Int, not a Text",
        "give an Int",
    );
    err1(
        &base("    given account.balance == 100", "    given account.balance > 100"),
        "a `given` fixes one value with `==`",
        "write it as `given account.id == ...` with a literal",
    );
    let listy = base(
        "    status   open | frozen",
        "    status   open | frozen\n    tags     List of Text up to 5",
    );
    err1(
        &listy.replace("    given account.balance == 100", "    given count of amount == 1"),
        "`count of` needs a list",
        "count a list field",
    );
    err1(
        &listy.replace("    given account.balance == 100", "    given count of account.tags == many"),
        "a count is a whole number",
        "given count of invoice.lines == 0",
    );
    err1(
        &listy.replace("    given account.balance == 100", "    given count of account.tags == 9"),
        "this list holds 0 to 5 items",
        "pick a count from 0 to 5",
    );
    err1(
        &listy.replace("    given account.balance == 100", "    given count of 5 == 1"),
        "`count of` in a `given` needs a parameter's list",
        "given count of invoice.lines == 0",
    );
    err1(
        &base("    given account.balance == 100", "    given Vault.find account.id == none"),
        "Vault is not a port of this module",
        "a `given` can fix what one of this module's port queries returns",
    );
    err1(
        &base("    given account.balance == 100", "    given Ledger.save account == none"),
        "port Ledger has no query `save`",
        "list `query save` under port Ledger",
    );
    err1(
        &base("    given account.balance == 100", "    given 1 == 1"),
        "a `given` fixes a parameter, a field, a list's count or a port query",
        "write it as `given account.id == ...` with a literal",
    );
}

/// A likely typo gets a fix that names the word it was probably meant to be.
#[test]
fn typos_get_a_did_you_mean_fix() {
    err1(
        &format!("{BASE}\nquerry total account\n"),
        "a line at the left margin must start with `query` or `command`",
        "change `querry` to `query`",
    );
    err1(
        &base("  port Ledger", "  use Money\n  port Ledger"),
        "a module header line must start with `owns`, `uses`, `port` or `note`",
        "change `use` to `uses`",
    );
    err1(
        &base("  requires amount > 0", "  require amount > 0"),
        "an operation line must start with one of",
        "change `require` to `requires`",
    );
    err1(
        &base("requires amount > 0", "requires amont > 0"),
        "`amont` is not defined here",
        "change it to `amount`",
    );
    err1(
        &base("requires amount > 0", "requires account.balanse > 0"),
        "Account has no field `balanse`",
        "change `balanse` to `balance`; its fields are id, balance, status",
    );
    err1(
        &base("Ledger.save account", "Ledgr.save account"),
        "Ledgr is not a declared port or a module",
        "change `Ledgr` to `Ledger`",
    );
    err1(
        &base("requires amount > 0", "requires balanse_of account > 0"),
        "Account has no operation named `balanse_of`",
        "change `balanse_of` to `balance_of`",
    );
}

/// A suggestion must be something that would be valid where the typo is.
#[test]
fn typo_fixes_only_suggest_what_fits() {
    // A contract never calls a command, so `deposit` is not offered for `depositt`.
    let d = run(&[("account.mz", &base("requires amount > 0", "requires depositt > 0"))]);
    let hit = d.iter().find(|d| d.msg.contains("`depositt` is not defined here")).unwrap();
    assert!(!hit.fix.contains("`deposit`"), "{hit}");
    let d = run(&[("account.mz", &base("requires amount > 0", "requires deposite 1, to: account"))]);
    let hit = d.iter().find(|d| d.msg.contains("no operation named `deposite`")).unwrap();
    assert_eq!(hit.fix, "check the spelling, or declare it with `query` or `command`", "{hit}");
    // A module that isn't in `uses` is not offered.
    let other = "module Transfer\n  owns Transfer as Int\n\nquery same transfer\n  returns Transfer\n  does\n    transfer\n";
    let d = run(&[
        ("account.mz", &base("requires amount > 0", "requires Transfr.same 1 > 0")),
        ("transfer.mz", other),
    ]);
    let hit = d
        .iter()
        .find(|d| d.msg.contains("Transfr is not a declared port or a module"))
        .unwrap();
    assert!(!hit.fix.contains("`Transfer`"), "{hit}");
}

#[test]
fn because_errors() {
    err1(
        &base("  requires amount > 0", "  requires amount > 0 because"),
        "`because` needs a reason in double quotes",
        "write it as `because \"there is nothing to withdraw\"`",
    );
    err1(
        &base(
            "  requires amount > 0",
            "  requires amount > 0\n  ensures  amount > 0 because \"why\"",
        ),
        "only `requires` takes `because`",
        "remove `because ...` from this `ensures` line",
    );
    let reasoned = base("  requires amount > 0", "  requires amount > 0 because \"nothing to deposit\"");
    let reasoned = reasoned.replace(
        "    then account.balance == 150\n",
        "    then account.balance == 150\n  example nothing\n    deposit 0, to: account\n    then rejected because \"nothing to depsoit\"\n",
    );
    err1(
        &reasoned,
        "no `requires` of deposit gives the reason \"nothing to depsoit\"",
        "change the reason to \"nothing to deposit\"",
    );
    err1(
        &reasoned.replace("because \"nothing to depsoit\"", "because \"the moon is full\""),
        "no `requires` of deposit gives the reason \"the moon is full\"",
        "use one of the reasons deposit gives: \"nothing to deposit\"",
    );
    err1(
        &base(
            "    then account.balance == 150\n",
            "    then account.balance == 150\n  example nothing\n    deposit 0, to: account\n    then rejected because \"zero\"\n",
        ),
        "no `requires` of deposit gives the reason \"zero\"",
        "add `because \"zero\"` to the `requires` line this example breaks",
    );
}

/// A field whose type doesn't exist is one error, not one more at every use of the field.
#[test]
fn an_unknown_field_type_is_reported_once() {
    let src = base("    id       Id", "    id       Id\n    tip      Cents");
    let src = src.replacen(
        "    given account.balance == 100",
        "    given account.tip == 5\n    given account.balance == 100",
        1,
    );
    let diags = run(&[("account.mz", &src)]);
    expect(Level::Error, &diags, "there is no type named Cents", "define it with fields");
    let errors: Vec<String> = diags.iter().filter(|d| d.level == Level::Error).map(|d| d.to_string()).collect();
    assert_eq!(errors.len(), 1, "{}", errors.join("\n\n"));
}

#[test]
fn a_command_named_like_a_case_and_a_with_of_two_fields() {
    // `frozen` is a case and a command; `with` takes two fields as the one argument of save.
    let src = base(
        "command deposit amount is Int, to: account",
        "command frozen account
  writes Ledger
  requires account.status == open
  ensures  account.status == frozen
  example
    given account.status == open
    frozen account
    then account.status == frozen and account.balance == 0
  does
    Ledger.save account with status: frozen, balance: 0

command deposit amount is Int, to: account",
    );
    let diags = run(&[("account.mz", &src)]);
    let shown: Vec<String> = diags.iter().map(|d| d.to_string()).collect();
    assert!(diags.is_empty(), "{}", shown.join("\n\n"));
    // A bare name that is no case still reads as the call it names, and says what it takes.
    err1(
        &base("    account.balance\n", "    deposit\n"),
        "deposit takes 2 arguments, this call passes 0",
        "call it as `deposit amount, to: account`",
    );
}

#[test]
fn fixes_from_the_runs_review() {
    // The built-in ports, named at the `reads` line rather than in a body.
    err1(
        &base("  returns Int\n", "  returns Int\n  reads Clock\n"),
        "Clock is not a declared port",
        "declare it in the module header: `port Clock`, then `query now` and `returns Time` beneath",
    );
    err1(
        &base("  returns Int\n", "  returns Int\n  reads Session\n"),
        "Session is not a declared port",
        "declare it in the module header: `port Session`, then `query email` and `returns Text` beneath",
    );
    // A body of only comments is no body.
    err1(
        &base("    account.balance\n", "    note nothing yet\n"),
        "`does` has no body",
        "indent the body beneath `does`",
    );
    // A mistyped label after a `with` isn't folded into it, so the label error shows.
    err1(
        &base(
            "    Ledger.save account with balance: account.balance + amount\n",
            "    Ledger.save account with balance: account.balance + amount\n\nquery shift account, by: amount is Int\n  returns Int\n  does\n    amount\n\nquery nudge account\n  returns Int\n  does\n    shift account with status: frozen, bye: 5\n",
        ),
        "this argument needs the label `by:`",
        "call it as `shift account, by: amount`",
    );
}

#[test]
fn note_alone_names_a_value_and_note_or_stays_a_comment() {
    let src = "module Note
  owns Note
    id    Id
    text  Text
  note or use the other module first

query same note
  returns Note
  ensures result == note
  example
    given note.text == \"a\"
    same note
    then result == note
  does
    note
";
    let diags = run(&[("note.mz", src)]);
    let shown: Vec<String> = diags.iter().map(|d| d.to_string()).collect();
    assert!(diags.is_empty(), "{}", shown.join("\n\n"));
}
