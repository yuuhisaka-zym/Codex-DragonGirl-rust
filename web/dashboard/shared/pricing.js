// 官方 API 单价以美元 / 百万 Tokens 表示。价格核对日期与各费率的生效日期分别维护。
export const PRICE_DATE = '2026-12-12';
export const PRICE_SOURCE = 'https://developers.openai.com/api/docs/pricing';

// 6.2 两个型号共用长上下文门槛和速度倍率，极速优惠按太平洋时间到期。
const GPT_62_TERMS = {
  fast: 2,
  flex: 0.5,
  ultrafast: 6,
  ultrafastPromotion: { multiplier: 3, endsAt: Date.parse('2027-03-01T00:00:00-08:00') },
  longThreshold: 272000,
  effective: '2026-11-17T00:00:00-08:00',
};

// 5.6 的 Fast 短、长上下文分批上线。更早的档位价格缺少依据时保留空缺。
const GPT_56_TERMS = {
  fast: 2,
  flex: 0.5,
  longThreshold: 272000,
  fastFrom: Date.parse('2026-07-30T00:00:00-07:00'),
  fastLongFrom: Date.parse('2026-08-05T00:00:00-07:00'),
};
const GPT_56_RELEASE = '2026-07-09T00:00:00-07:00';
const GPT_56_PRICE_CUT = '2026-07-30T00:00:00-07:00';
const GPT_56_SOL_PROMOTION = '2026-08-21T00:00:00-07:00';
const GPT_6_SOL_LUNA_RELEASE = '2026-09-22T00:00:00-07:00';

// 每个费率适用于左闭右开的时间区间。官方只发布日期时，按太平洋时间的日界估算。
// 历史变更见 https://developers.openai.com/api/docs/changelog 与 https://openai.com/index/gpt-5-6/ 。
// 缓存写入采用 30 分钟标准费率。5.6 Sol 优惠结束后的费率待官方确认。
export const BUILTIN_PRICES = Object.freeze({
  // 6.3 Astra 的半价档适用于 Batch。缓存写入继续采用账本的 30 分钟费率。
  'gpt-6.3-astra': [{
    input: 8,
    cached: 0.4,
    cacheWrite: 10,
    output: 40,
    fast: 2,
    batch: 0.5,
    longThreshold: 272000,
    effective: '2026-12-11T00:00:00-08:00',
  }],
  'gpt-6.2-astra': [{
    ...GPT_62_TERMS,
    input: 8,
    cached: 0.4,
    cacheWrite: 10,
    output: 40,
  }],
  'gpt-6.2-sol': [{
    ...GPT_62_TERMS,
    input: 2,
    cached: 0.1,
    cacheWrite: 2.5,
    output: 10,
  }],
  'gpt-6.1-sol': [{
    input: 2,
    cached: 0.1,
    cacheWrite: 2.5,
    output: 10,
    fast: 2,
    flex: 0.5,
    ultrafast: 6,
    ultrafastFrom: Date.parse('2026-10-08T00:00:00-07:00'),
    longThreshold: 272000,
    effective: '2026-09-29T00:00:00-07:00',
  }],
  'gpt-6.1-terra': [{
    input: 1,
    cached: 0.05,
    cacheWrite: 1.25,
    output: 5,
    fast: 2,
    flex: 0.5,
    longThreshold: 272000,
    effective: '2026-10-26T00:00:00-07:00',
  }],
  'gpt-6-astra': [{
    input: 10,
    cached: 1,
    cacheWrite: 12.5,
    output: 50,
    fast: 2,
    flex: 0.5,
    ultrafast: 6,
    ultrafastFrom: Date.parse('2026-09-29T00:00:00-07:00'),
    longThreshold: 272000,
    effective: '2026-09-03T00:00:00-07:00',
  }],
  'gpt-6-sol': [{
    input: 2,
    cached: 0.2,
    cacheWrite: 2.5,
    output: 10,
    fast: 2,
    flex: 0.5,
    longThreshold: 272000,
    effective: GPT_6_SOL_LUNA_RELEASE,
  }],
  'gpt-6-luna': [{
    input: 0.1,
    cached: 0.01,
    cacheWrite: 0.125,
    output: 0.5,
    fast: 2,
    flex: 0.5,
    longThreshold: 272000,
    effective: GPT_6_SOL_LUNA_RELEASE,
  }],
  'gpt-5.6-sol': [
    {
      ...GPT_56_TERMS,
      input: 5,
      cached: 0.5,
      cacheWrite: 6.25,
      output: 30,
      effective: GPT_56_RELEASE,
      until: GPT_56_SOL_PROMOTION,
    },
    {
      ...GPT_56_TERMS,
      input: 4,
      cached: 0.4,
      cacheWrite: 5,
      output: 20,
      effective: GPT_56_SOL_PROMOTION,
      until: '2026-12-01T00:00:00-08:00',
    },
  ],
  'gpt-5.6-terra': [
    {
      ...GPT_56_TERMS,
      input: 2.5,
      cached: 0.25,
      cacheWrite: 3.125,
      output: 15,
      effective: GPT_56_RELEASE,
      until: GPT_56_PRICE_CUT,
    },
    {
      ...GPT_56_TERMS,
      input: 2,
      cached: 0.2,
      cacheWrite: 2.5,
      output: 12,
      effective: GPT_56_PRICE_CUT,
    },
  ],
  'gpt-5.6-luna': [
    {
      ...GPT_56_TERMS,
      input: 1,
      cached: 0.1,
      cacheWrite: 1.25,
      output: 6,
      effective: GPT_56_RELEASE,
      until: GPT_56_PRICE_CUT,
    },
    {
      ...GPT_56_TERMS,
      input: 0.2,
      cached: 0.02,
      cacheWrite: 0.25,
      output: 1.2,
      effective: GPT_56_PRICE_CUT,
    },
  ],
});
