import type { Plugin } from "#oxlint/plugins";

const plugin: Plugin = {
  meta: { name: "eslint-plugin-vue" },
  rules: {
    "my-team-rule": {
      create() {
        return {};
      },
    },
  },
};

export default plugin;
