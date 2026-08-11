export default {
  extends: ["@commitlint/config-conventional"],
  rules: {
    "type-enum": [
      2,
      "always",
      ["feat", "fix", "refactor", "chore", "docs", "perf", "test", "build", "ci"],
    ],
    "scope-enum": [
      2,
      "always",
      [
        "core",
        "search",
        "indexer",
        "protocol",
        "plugin-host",
        "plugin-sdk",
        "config",
        "platform",
        "updater",
        "updater-helper",
        "app",
        "docs",
        "workflow",
        "repo",
      ],
    ],
    "header-max-length": [2, "always", 72],
    "subject-case": [2, "never", ["sentence-case", "start-case", "pascal-case", "upper-case"]],
    "body-max-line-length": [0, "always"],
    "footer-max-line-length": [0, "always"],
  },
};
