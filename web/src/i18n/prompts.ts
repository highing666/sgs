import type {
  CardId,
  ChooseOptionReason,
  ChooseZoneReason,
  PlayerView,
  PromptOptionKey,
  RespondKind,
  RespondReason,
  RespondSkillHint,
  Seat,
  SelectCardsReason,
  SelectTargetsReason,
  SkillId,
  Timing,
  UsableSkillHint,
} from "../generated/protocol";
import { CARD_KIND_NAMES } from "./cards";
import { SKILL_DICT } from "./skills";

export const RESPOND_KIND_META: Record<
  RespondKind,
  { verb: string; badgeClass: string; desc: string }
> = {
  Use: {
    verb: "使用",
    badgeClass: "border-amber-400/60 bg-amber-500/20 text-amber-200",
    desc: "产生卡牌使用结算流程",
  },
  Respond: {
    verb: "打出",
    badgeClass: "border-sky-400/60 bg-sky-500/20 text-sky-200",
    desc: "响应交出牌张，不产生独立使用流程",
  },
  Discard: {
    verb: "弃置",
    badgeClass: "border-rose-400/60 bg-rose-500/20 text-rose-200",
    desc: "将指定手牌置入弃牌堆",
  },
};

export const RESPOND_REASON_NAMES: Record<RespondReason, string> = {
  Slash: "响应【杀】",
  Duel: "响应【决斗】",
  SavageAssault: "响应【南蛮入侵】",
  ArcheryAttack: "响应【万箭齐发】",
  Collateral: "响应【借刀杀人】",
  Blade: "青龙偃月刀追击",
  Luanwu: "响应【乱武】",
  Nullification: "无懈可击窗口",
  Dying: "濒死求救",
  Hujia: "响应【护驾】",
  Jijiang: "响应【激将】",
  Songwei: "响应【颂威】",
};

export function formatRespondSkillInstruction(hint: RespondSkillHint): string {
  const skillName = SKILL_DICT[hint.skill_id].name;
  const outputName = CARD_KIND_NAMES[hint.output_kind];
  return `${skillName}：请选择 ${hint.card_count} 张高亮牌视为【${outputName}】`;
}

const PLAY_SKILL_INSTRUCTIONS: Partial<Record<SkillId, string>> = {
  Spear: "丈八蛇矛：请选择 2 张手牌并指定【杀】目标",
  Wusheng: "武圣：请选择 1 张红色手牌或装备牌并指定【杀】目标",
  Longdan: "龙胆：请选择 1 张【闪】并指定【杀】目标",
  Huoji: "火计：请选择 1 张红色手牌并指定 1 名有手牌的目标",
  Lianhuan: "连环：请选择 1 张梅花手牌，指定 1~2 名目标或直接重铸",
  Qixi: "奇袭：请选择 1 张黑色手牌或装备牌并指定 1 名目标",
  Luanji: "乱击：请选择 2 张同花色手牌视为使用【万箭齐发】",
  Quhu: "驱虎：请指定 1 名体力大于你且有手牌的角色拼点",
  Rende: "仁德：请选择至少 1 张手牌并指定 1 名其他角色交给对方",
  Jijiang: "激将：请指定攻击范围内的【杀】目标（由其他蜀势力角色响应）",
  Yijue: "义绝：请弃置 1 张牌并指定 1 名有手牌的其他角色",
  Zhiheng: "制衡：请选择任意张手牌或装备牌弃置并摸等量牌",
  Kurou: "苦肉：请选择 1 张手牌或装备牌弃置并失去 1 点体力",
  Fanjian: "反间：请选择 1 张手牌并指定 1 名其他角色",
  Guose: "国色：请选择模式，再选 1 张方块牌并指定目标",
  Jieyin: "结姻：请选择 2 张手牌并指定 1 名已受伤男性角色",
  Dimeng: "缔盟：请先选 2 名其他角色，再弃置两者手牌差张数的牌",
  Tianyi: "天义：请指定 1 名有手牌的其他角色拼点",
  Qingnang: "青囊：请选择 1 张手牌并指定 1 名已受伤角色回复 1 点体力",
  Lijian: "离间：请选择 1 张牌，并依次指定 2 名男性角色（目标1 先打出【杀】）",
  Huangtian: "黄天：请选择 1 张手牌【闪】或【闪电】交给主公张角",
  Luanwu: "乱武（限定技）：点击确认立即发动，令所有其他角色使用【杀】或失去体力",
};

const PLAY_SKILL_OPTION_LABELS: Partial<
  Record<SkillId, Record<number, string>>
> = {
  Guose: {
    0: "贴【乐不思蜀】",
    1: "弃场上【乐不思蜀】",
  },
};

export function formatPlaySkillOptionLabel(
  skillId: SkillId,
  option: number,
): string {
  return PLAY_SKILL_OPTION_LABELS[skillId]?.[option] ?? `模式 ${option + 1}`;
}

export function formatPlaySkillInstruction(
  hint: UsableSkillHint,
  view: PlayerView,
  selectedTargets: readonly Seat[],
  selectedCardIds: readonly CardId[],
): string {
  if (
    hint.card_count_rule === "TargetHandDiff" &&
    selectedTargets.length === 2
  ) {
    const a = view.seats[selectedTargets[0]];
    const b = view.seats[selectedTargets[1]];
    const diff = a && b ? Math.abs(a.hand_count - b.hand_count) : 0;
    const skillName = SKILL_DICT[hint.skill_id].name;
    return `${skillName}：已选 ${selectedTargets[0] + 1}号位 与 ${selectedTargets[1] + 1}号位，需弃置 ${diff} 张牌（已选 ${selectedCardIds.length} 张）`;
  }
  return (
    PLAY_SKILL_INSTRUCTIONS[hint.skill_id] ??
    `【${SKILL_DICT[hint.skill_id].name}】请按高亮提示选择牌或目标`
  );
}

export const CHOOSE_ZONE_REASON_NAMES: Record<ChooseZoneReason, string> = {
  Snatch: "顺手牵羊：获得目标一张牌",
  Dismantlement: "过河拆桥：弃置目标一张牌",
  IceSword: "寒冰剑：弃置目标一张牌",
  KylinBow: "麒麟弓：弃置目标一张坐骑牌",
  SkillPick: "技能选牌：选择目标一张牌",
  Fankui: "反馈：获得伤害来源一张牌",
  Tuxi: "突袭：获得目标一张手牌",
  QiaobianDraw: "巧变（摸牌）：获得目标一张手牌",
  QiaobianMove: "巧变（移牌）：选择要移动的场上牌",
  Liyu: "利驭：获得目标一张牌",
};

export const SELECT_CARDS_REASON_NAMES: Record<SelectCardsReason, string> = {
  DiscardPhase: "弃牌阶段：请弃置超出上限的手牌",
  Pindian: "拼点：请暗选 1 张手牌用于拼点",
  FireAttackShow: "火攻：请展示 1 张手牌",
  FireAttackDiscard: "火攻：请弃置 1 张同花色手牌造成火焰伤害",
  AxeForceHit: "贯石斧：请弃置 2 张牌令此【杀】强制造成伤害",
  DoubleSwordsDiscard: "雌雄双股剑：请弃置 1 张手牌",
  AmazingGrace: "五谷丰登：请从亮出牌中选择 1 张获得",
  Retrial: "改判：请选择 1 张牌替换当前判定牌",
  QiaobianSkip: "巧变：请弃置 1 张手牌以跳过当前阶段",
  YijueShow: "义绝：请展示 1 张手牌",
  TieqiDiscard: "铁骑：请弃置 1 张同花色牌以保留闪避资格",
  LiuliDiscard: "流离：请弃置 1 张牌转移此【杀】",
  JizhiDiscard: "集智：是否弃置此基本牌令本回合手牌上限+1",
};

export const SELECT_TARGETS_REASON_NAMES: Record<SelectTargetsReason, string> = {
  SkillTarget: "请选择技能目标角色",
  TransferTarget: "转移目标：请选择新的合法目标角色",
  CancelTarget: "奋威：请选择要取消目标的角色",
  Fangzhu: "放逐：请选择 1 名其他角色翻面并摸牌",
  Jieming: "节命：请选择 1 名角色补手牌至体力上限",
  Tuxi: "突袭：请选择要抽取手牌的目标角色",
  QiaobianDraw: "巧变：请选择至多 2 名有手牌的其他角色",
  QiaobianMoveSource: "巧变：请选择要移出场上牌的来源角色",
  QiaobianMoveDest: "巧变：请选择接收该场上牌的目标角色",
  YajiaoGive: "涯角：请选择 1 名角色获得展示的牌",
  Lianying: "连营：请选择至多等量名角色各摸 1 张牌",
  QuhuDamage: "驱虎：请选择其攻击范围内 1 名角色受到 1 点伤害",
  LiyuDuel: "利驭：请选择另一名角色作为决斗目标",
  Leiji: "雷击：请选择 1 名角色作为雷击目标",
  LuanwuSlash: "乱武：请选择距离最近的目标使用【杀】",
};

export const CHOOSE_OPTION_REASON_NAMES: Record<ChooseOptionReason, string> = {
  DoubleSwordsChoice: "雌雄双股剑：请选择应对方式",
  FanjianChoice: "反间：请选择应对方式",
  RendeVirtualBasic: "仁德：本阶段已给出满 2 张牌，可视为使用一张基本牌",
  YijueHeal: "义绝：目标展示红牌，是否令其回复 1 点体力",
  YajiaoDiscard: "涯角：展示牌类别不同，请选择处置方式",
};

const OPTION_KEY_LABELS: Record<PromptOptionKey, string> = {
  DiscardHandCard: "弃置一张手牌",
  AttackerDrawCard: "令对方摸一张牌",
  HealTarget: "令目标回复 1 点体力",
  Decline: "放弃",
  Discard: "弃置该牌",
  KeepOnTop: "放回牌堆顶",
  ShowAndDiscardSuit: "展示手牌并弃置同花色所有牌",
  LoseHp: "失去 1 点体力",
  Slash: "视为使用【杀】",
  FireSlash: "视为使用【火杀】",
  ThunderSlash: "视为使用【雷杀】",
  Peach: "视为使用【桃】",
  Alcohol: "视为使用【酒】",
  Pass: "不使用（跳过）",
};

export function formatOptionKey(key: PromptOptionKey): string {
  return OPTION_KEY_LABELS[key];
}

export const TIMING_NAMES: Record<Timing, string> = {
  TurnStart: "回合开始时",
  PhasePrepareStart: "准备阶段",
  PhaseJudgeStart: "判定阶段",
  PhaseDrawStart: "摸牌阶段",
  PhaseDrawCount: "摸牌数量结算",
  PhasePlayStart: "出牌阶段",
  PhaseDiscardStart: "弃牌阶段",
  PhaseEndStart: "结束阶段",
  TurnEnd: "回合结束时",
  BeforeCardsMove: "牌移动前",
  AfterCardsMove: "牌移动后",
  CardUsing: "使用牌时",
  TargetSpecified: "指定目标后",
  TargetConfirmed: "成为目标后",
  BeforeDamage: "造成伤害时",
  DamageModify: "伤害数值修正",
  DamageTaken: "受到伤害时",
  Damaged: "受到伤害后",
  Dying: "濒死时",
  BeforeDeath: "死亡前",
  Death: "死亡时",
  JudgeRetrial: "判定牌生效前（改判）",
  JudgeResolved: "判定牌生效后",
  CardResponded: "打出牌时",
  BeforeTrickEffect: "锦囊生效前",
  AfterLoseHp: "失去体力后",
  DamageDealt: "造成伤害后",
};
