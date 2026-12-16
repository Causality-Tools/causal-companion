// The scratch script's reading of a harness command (S369): an empty answer is told from a command that
// failed, one that was refused and one that answered with something else; and a run of commands is read
// from a file. Nothing is built or run here.
import { describe, expect, it } from "vitest";
// @ts-expect-error a plain script of the repo, with no types of its own
import { builtProgram, commandsIn, reply, replyInWords, windowStart, words } from "../../scripts/scratch-run.mjs";

describe("how the scratch window is started", () => {
  it("shows the system's dialogs to a person, whatever an earlier look left in the environment", () => {
    for (const options of [[], ["--built"]]) {
      const start = windowStart(options, "/data", { PATH: "/bin", LOOK_TOKEN_FILE: "/old/token" });
      expect(start.look).toBe(false);
      expect(start.env.LOOK_TOKEN_FILE).toBeUndefined();
      expect(start.env).toMatchObject({ PATH: "/bin", CC_DATA_DIR: "/data" });
    }
  });

  it("answers them from a script only when told to, and keeps its own options from tauri", () => {
    const start = windowStart(["--look", "--built", "--no-watch"], "/data");
    expect(start.env).toEqual({ CC_DATA_DIR: "/data", LOOK_TOKEN_FILE: "/data/look/token", LOOK_BUILT: "1" });
    expect(start.tauri).toEqual(["--no-watch"]);
  });
});

describe("a harness command's reply", () => {
  it("is rows when it answered with some", () => {
    const r = reply({ status: 0, stdout: '{"kind":"project","name":"Demo"}\n{"kind":"project","name":"Other"}\n' });
    expect(r.state).toBe("rows");
    expect(r.rows.map((p: { name: string }) => p.name)).toEqual(["Demo", "Other"]);
    expect(replyInWords("projects", r)).toBeNull();
  });

  it("is an empty answer only when the command ended well with nothing to list", () => {
    const r = reply({ status: 0, stdout: "\n" });
    expect(r).toEqual({ state: "empty", code: 0, rows: [] });
    expect(replyInWords("projects", r)).toBeNull();
  });

  it("is a refusal when the harness said no, with its reason and what to do", () => {
    const r = reply({
      status: 1,
      stdout: '{"kind":"error","problem":"store/in-use","message":"Another harness has this folder open.","next_step":"Wait for it to end."}\n',
    });
    expect(r.state).toBe("refused");
    expect(replyInWords("host list", r)).toBe(
      "harness host list was refused (store/in-use): Another harness has this folder open. Wait for it to end.",
    );
  });

  it("is a failure when the command ended badly and said nothing, could not start, or was ended", () => {
    const silent = reply({ status: 101, stdout: "" });
    expect(silent.state).toBe("failed");
    expect(replyInWords("projects", silent)).toBe("harness projects failed: it ended with exit code 101 and no word of why.");
    expect(reply({ error: new Error("spawn ENOENT"), status: null, stdout: "" }).why).toBe("it could not be started: spawn ENOENT");
    expect(reply({ status: null, signal: "SIGKILL", stdout: "" }).why).toBe("it was ended by SIGKILL");
  });

  it("is bad JSON when any line is not a JSON object, whatever the exit code", () => {
    for (const stdout of ['{"kind":"project"}\nthread main panicked\n', '{"kind":"proj', "[1,2]\n", '"words"\n']) {
      const r = reply({ status: 0, stdout });
      expect(r.state, stdout).toBe("bad-json");
      expect(replyInWords("projects", r)).toContain("is not its JSON");
    }
  });

  it("keeps the exit code of a run that answered and needs approval", () => {
    const r = reply({ status: 3, stdout: '{"kind":"needs_approval","tool":"write_file"}\n' });
    expect([r.state, r.code]).toEqual(["rows", 3]);
  });
});

describe("a run of commands", () => {
  it("is read one command a line, quoted words whole, comments and blank lines skipped", () => {
    const text = '# set up\nproject new Demo --folder "/tmp/made up/folder"\n\nmap Demo\nask Demo \'What led to the delay?\'\n';
    expect(commandsIn(text)).toEqual([
      ["project", "new", "Demo", "--folder", "/tmp/made up/folder"],
      ["map", "Demo"],
      ["ask", "Demo", "What led to the delay?"],
    ]);
    expect(words('note ""')).toEqual(["note", ""]);
    expect(() => words('ask Demo "unfinished')).toThrow("a quote is not closed");
  });

  it("finds the program cargo built among its messages", () => {
    const lines = [
      '{"reason":"compiler-artifact","target":{"name":"cc_cli"},"executable":null}',
      '{"reason":"compiler-artifact","target":{"name":"harness"},"executable":"/repo/target/debug/harness"}',
      '{"reason":"build-finished","success":true}',
    ].join("\n");
    expect(builtProgram(lines)).toBe("/repo/target/debug/harness");
    expect(builtProgram('{"reason":"build-finished","success":false}')).toBeNull();
  });
});
