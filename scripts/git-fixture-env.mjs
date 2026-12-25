import { devNull } from "node:os";

// A child can inherit a caller's repository and index even with cwd set to a
// temporary directory. Also exclude signing rules, hooks and URL rewrites from
// user and system config. The only remote these tests use is a local bare repo.
export function gitFixtureEnv(source = process.env) {
  return {
    ...Object.fromEntries(Object.entries(source).filter(([key]) => !/^GIT_/i.test(key) && key !== "SKIP_CHANGELOG")),
    GIT_CONFIG_GLOBAL: devNull,
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_ALLOW_PROTOCOL: "file",
  };
}
