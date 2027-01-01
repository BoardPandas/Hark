// Not os.devNull: Node spells it \\.\nul on Windows, which Git 2.56 refuses to open.
export const NULL_DEVICE = process.platform === "win32" ? "NUL" : "/dev/null";

// A child can inherit a caller's repository and index even with cwd set to a
// temporary directory. Also exclude signing rules, hooks and URL rewrites from
// user and system config. The only remote these tests use is a local bare repo.
export function gitFixtureEnv(source = process.env) {
  return {
    ...Object.fromEntries(Object.entries(source).filter(([key]) => !/^GIT_/i.test(key) && key !== "SKIP_CHANGELOG")),
    GIT_CONFIG_GLOBAL: NULL_DEVICE,
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_ALLOW_PROTOCOL: "file",
  };
}
