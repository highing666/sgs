import { GENERAL_CATALOG, type GeneralCode } from "../generated/generals";
import type { GeneralId, Kingdom, SkillId } from "../generated/protocol";

export interface GeneralText {
  readonly name: string;
  readonly brief: string;
}

export interface GeneralInfo {
  readonly id: GeneralId;
  readonly code: GeneralCode;
  readonly name: string;
  readonly kingdom: Kingdom;
  readonly maxHp: number;
  readonly isLordGeneral: boolean;
  readonly skills: readonly SkillId[];
  readonly brief: string;
}

/**
 * Localized display text only (structural metadata comes from `web/src/generated/generals.ts`).
 */
export const GENERAL_TEXT: Record<GeneralCode, GeneralText> = {
  // Wei
  jie_caocao: {
    name: "界曹操",
    brief: "奸雄：受到伤害收牌并摸1；护驾：令魏将代为打出【闪】",
  },
  jie_simayi: {
    name: "界司马懿",
    brief: "反馈：受伤拿来源牌；鬼才：以任意牌改判",
  },
  jie_guojia: {
    name: "界郭嘉",
    brief: "天妒：收判定牌；遗计：受伤摸2牌并可分配",
  },
  jie_zhangliao: {
    name: "界张辽",
    brief: "突袭：少摸牌改为抽取他席手牌",
  },
  jie_zhenji: {
    name: "界甄姬",
    brief: "倾国：黑手牌当【闪】；洛神：准备阶段连判收黑牌且本回合不计入手牌上限",
  },
  xunyu: {
    name: "荀彧",
    brief: "驱虎：拼点借力打伤；节命：受伤令队友补手牌",
  },
  caopi: {
    name: "曹丕",
    brief: "行殇：收阵亡牌；放逐：受伤令人翻面摸牌；颂威：魏黑判摸牌",
  },
  zhanghe: {
    name: "张郃",
    brief: "巧变：弃牌跳过阶段，可偷牌或移置场上牌",
  },
  // Shu
  jie_liubei: {
    name: "界刘备",
    brief: "仁德：分牌满2张视为使用基本牌；激将：令蜀将代为打出【杀】",
  },
  jie_guanyu: {
    name: "界关羽",
    brief: "武圣：红牌当【杀】；义绝：弃牌封技禁手牌并增伤",
  },
  jie_zhangfei: {
    name: "界张飞",
    brief: "咆哮：出牌阶段使用【杀】无次数限制",
  },
  jie_zhaoyun: {
    name: "界赵云",
    brief: "龙胆：杀闪互转；涯角：回合外用牌看顶牌分发",
  },
  jie_machao: {
    name: "界马超",
    brief: "马术：距离-1；铁骑：使用【杀】封技并强命判定",
  },
  zhugeliang: {
    name: "诸葛亮",
    brief: "观星：重排牌堆顶至多5牌；空城：空手免疫杀决斗",
  },
  jie_huangyueying: {
    name: "界黄月英",
    brief: "集智：用锦囊摸牌；奇才：锦囊无距离限制",
  },
  wolong_zhuge: {
    name: "卧龙诸葛",
    brief: "八阵：自带八卦；火计：红手牌当火攻；看破：黑手牌当无懈",
  },
  pangtong: {
    name: "庞统",
    brief: "连环：梅花手牌当铁索/重铸；涅槃：限定技满血复活",
  },
  // Wu
  jie_sunquan: {
    name: "界孙权",
    brief: "制衡：换牌（全弃多摸1）；救援：吴将救桃加成",
  },
  jie_ganning: {
    name: "界甘宁",
    brief: "奇袭：黑牌当过河拆桥；奋威：限定技取消多目标锦囊",
  },
  jie_huanggai: {
    name: "界黄盖",
    brief: "苦肉：弃牌失去1点体力；诈降：失去体力摸3且红【杀】强命多刀",
  },
  jie_zhouyu: {
    name: "界周瑜",
    brief: "英姿：多摸1且上限看体力上限；反间：交牌逼弃同花色或失去体力",
  },
  jie_daqiao: {
    name: "界大乔",
    brief: "国色：方块当乐或拆乐摸1；流离：弃牌转移【杀】",
  },
  jie_luxun: {
    name: "界陆逊",
    brief: "谦逊：遇单体锦囊扣牌避祸；连营：空手令多人摸牌",
  },
  sunshangxiang: {
    name: "孙尚香",
    brief: "结姻：弃2牌与受伤男性同回血；枭姬：失装备摸2牌",
  },
  lusu: {
    name: "鲁肃",
    brief: "好施：多摸2牌分牌；缔盟：弃差值交换两人手牌",
  },
  taishici: {
    name: "太史慈",
    brief: "天义：拼点赢则多使用【杀】、无距离且多指一目标",
  },
  // Qun
  huatuo: {
    name: "华佗",
    brief: "急救：回合外红牌当【桃】；青囊：弃1手牌回1血",
  },
  jie_lvbu: {
    name: "界吕布",
    brief: "无双：杀需双闪、决斗需双杀；利驭：杀伤拿牌并逼决斗",
  },
  jie_diaochan: {
    name: "界貂蝉",
    brief: "离间：弃牌令两男性决斗；闭月：回合结束摸牌",
  },
  yuanshao: {
    name: "袁绍",
    brief: "乱击：两张同花色当万箭齐发；血裔：群势力增手牌上限",
  },
  zhangjiao: {
    name: "张角",
    brief: "雷击：使用或打出【闪】判黑桃造成2点雷伤；鬼道：黑牌改判；黄天：群将交闪",
  },
  jiaxu: {
    name: "贾诩",
    brief: "完杀：回合内禁他用【桃】；乱武：全场使用【杀】或失去体力；帷幕：免疫黑锦囊",
  },
};

export const GENERALS_DICT: readonly GeneralInfo[] = GENERAL_CATALOG.map(
  (meta) => {
    const text = GENERAL_TEXT[meta.code];
    return {
      id: meta.id,
      code: meta.code,
      name: text.name,
      kingdom: meta.kingdom,
      maxHp: meta.max_hp,
      isLordGeneral: meta.is_lord_general,
      skills: meta.skills,
      brief: text.brief,
    };
  },
);

export function getGeneralInfo(
  id: GeneralId | null | undefined,
): GeneralInfo | null {
  if (id === null || id === undefined) {
    return null;
  }
  return GENERALS_DICT[id] ?? null;
}

export function getGeneralName(id: GeneralId | null | undefined): string {
  return getGeneralInfo(id)?.name ?? "未亮将";
}
