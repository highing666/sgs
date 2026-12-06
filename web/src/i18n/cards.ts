import type {
  CardKind,
  DamageElement,
  EquipSlot,
  Kingdom,
  MatchResult,
  Phase,
  Rank,
  Role,
  SpecialPileKind,
  Suit,
} from "../generated/protocol";

export const CARD_KIND_NAMES: Record<CardKind, string> = {
  Slash: "杀",
  FireSlash: "火杀",
  ThunderSlash: "雷杀",
  Jink: "闪",
  Peach: "桃",
  Alcohol: "酒",
  Snatch: "顺手牵羊",
  Dismantlement: "过河拆桥",
  ExNihilo: "无中生有",
  Duel: "决斗",
  Collateral: "借刀杀人",
  SavageAssault: "南蛮入侵",
  ArcheryAttack: "万箭齐发",
  PeachGarden: "桃园结义",
  AmazingGrace: "五谷丰登",
  Nullification: "无懈可击",
  FireAttack: "火攻",
  IronChain: "铁索连环",
  Indulgence: "乐不思蜀",
  SupplyShortage: "兵粮寸断",
  Lightning: "闪电",
  ZhugeCrossbow: "诸葛连弩",
  DoubleSwords: "雌雄双股剑",
  QinggangSword: "青釭剑",
  Blade: "青龙偃月刀",
  Spear: "丈八蛇矛",
  Axe: "贯石斧",
  Halberd: "方天画戟",
  KylinBow: "麒麟弓",
  IceSword: "寒冰剑",
  GudingBlade: "古锭刀",
  Fan: "朱雀羽扇",
  EightDiagram: "八卦阵",
  RenwangShield: "仁王盾",
  VineArmor: "藤甲",
  SilverLion: "白银狮子",
  Chitu: "赤兔 (-1)",
  Dayuan: "大宛 (-1)",
  Zixing: "紫骍 (-1)",
  Jueying: "绝影 (+1)",
  Dilu: "的卢 (+1)",
  Zhuahuangfeidian: "爪黄飞电 (+1)",
  Hualiu: "骅骝 (+1)",
};

export const SUIT_META: Record<
  Suit,
  { symbol: string; name: string; isRed: boolean }
> = {
  Spade: { symbol: "♠", name: "黑桃", isRed: false },
  Heart: { symbol: "♥", name: "红桃", isRed: true },
  Club: { symbol: "♣", name: "梅花", isRed: false },
  Diamond: { symbol: "♦", name: "方块", isRed: true },
};

export function formatRank(rank: Rank): string {
  switch (rank) {
    case 1:
      return "A";
    case 11:
      return "J";
    case 12:
      return "Q";
    case 13:
      return "K";
    default:
      return String(rank);
  }
}

export function formatCardBrief(kind: CardKind, suit: Suit, rank: Rank): string {
  return `${SUIT_META[suit].symbol}${formatRank(rank)}【${CARD_KIND_NAMES[kind]}】`;
}

export const EQUIP_SLOT_NAMES: Record<EquipSlot, string> = {
  Weapon: "武器",
  Armor: "防具",
  OffensiveHorse: "-1马",
  DefensiveHorse: "+1马",
};

export const ROLE_NAMES: Record<Role, string> = {
  Lord: "主公",
  Loyalist: "忠臣",
  Rebel: "反贼",
  Renegade: "内奸",
};

export const ROLE_BADGE_CLASSES: Record<Role, string> = {
  Lord: "bg-amber-500/20 text-amber-300 ring-amber-500/50",
  Loyalist: "bg-sky-500/20 text-sky-300 ring-sky-500/50",
  Rebel: "bg-emerald-500/20 text-emerald-300 ring-emerald-500/50",
  Renegade: "bg-purple-500/20 text-purple-300 ring-purple-500/50",
};

export const KINGDOM_META: Record<
  Kingdom,
  { name: string; badgeClass: string; borderClass: string }
> = {
  Wei: {
    name: "魏",
    badgeClass: "bg-blue-500/20 text-blue-300 ring-blue-500/40",
    borderClass: "border-blue-500/35",
  },
  Shu: {
    name: "蜀",
    badgeClass: "bg-rose-500/20 text-rose-300 ring-rose-500/40",
    borderClass: "border-rose-500/35",
  },
  Wu: {
    name: "吴",
    badgeClass: "bg-emerald-500/20 text-emerald-300 ring-emerald-500/40",
    borderClass: "border-emerald-500/35",
  },
  Qun: {
    name: "群",
    badgeClass: "bg-stone-500/25 text-stone-200 ring-stone-400/40",
    borderClass: "border-stone-500/40",
  },
};

export const PHASE_NAMES: Record<Phase, string> = {
  Prepare: "准备阶段",
  Judge: "判定阶段",
  Draw: "摸牌阶段",
  Play: "出牌阶段",
  Discard: "弃牌阶段",
  End: "结束阶段",
};

export const MATCH_RESULT_NAMES: Record<MatchResult, string> = {
  LordLoyalistWin: "主忠方获胜",
  RebelWin: "反贼方获胜",
  RenegadeWin: "内奸获胜",
  DrawByTurnLimit: "达到回合上限（平局）",
};

export const DAMAGE_ELEMENT_NAMES: Record<DamageElement, string> = {
  Normal: "普通",
  Fire: "火焰",
  Thunder: "雷电",
};

export const SPECIAL_PILE_NAMES: Record<SpecialPileKind, string> = {
  Qianxun: "谦逊",
  PublicPile: "武将牌上",
};
