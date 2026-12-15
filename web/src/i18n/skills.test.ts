import { describe, expect, it } from "vitest";

import { GENERAL_TEXT, GENERALS_DICT } from "./generals";
import { SKILL_DICT } from "./skills";

describe("Jie Zhenji Luoshen localized descriptions", () => {
  it("documents that Luoshen cards do not count toward hand limit during the current Turn", () => {
    expect(SKILL_DICT.Luoshen.name).toBe("洛神");
    expect(SKILL_DICT.Luoshen.desc).toContain("准备阶段");
    expect(SKILL_DICT.Luoshen.desc).toContain("判定");
    expect(SKILL_DICT.Luoshen.desc).toContain("本回合");
    expect(SKILL_DICT.Luoshen.desc).toContain("不计入手牌上限");
  });

  it("includes Luoshen hand-limit exemption in Jie Zhenji general brief", () => {
    const jieZhenji = GENERALS_DICT.find((g) => g.code === "jie_zhenji");
    expect(jieZhenji).toBeDefined();
    expect(GENERAL_TEXT.jie_zhenji.brief).toContain("本回合不计入手牌上限");
    expect(jieZhenji?.brief).toContain("本回合不计入手牌上限");
  });
});
