import { describe, expect, it } from "vitest";
import type { ModelListing, ModelProfile } from "../types";
import { ModelLists } from "./modelLists";

const profile = (patch: Partial<ModelProfile> = {}): ModelProfile => ({
  id: "service",
  name: "服务",
  provider: "openai",
  baseUrl: "https://a.example/v1",
  model: "",
  effort: "default",
  fast: false,
  connectionFile: "",
  keepAlive: "",
  context: 0,
  keyTarget: { provider: "openai", baseUrl: "https://a.example/v1" },
  ...patch
});

/** 假的后端和本机存储。账号由 key 决定，回答由测试决定什么时候给。 */
function setup() {
  const disk = new Map<string, string>();
  const waiting: { url: string; reply(ids: string[]): void; fail(why: string): void }[] = [];
  const world = { key: "one", now: 1_000, requests: 0 };
  const scope = (item: ModelProfile) => `${item.baseUrl}|${world.key}`;
  const start = () =>
    new ModelLists(
      {
        modelScope: async (item) => scope(item),
        listModels: (item) => {
          world.requests += 1;
          const asked = scope(item);
          return new Promise<ModelListing>((resolve, reject) => {
            waiting.push({
              url: item.baseUrl,
              reply: (ids) => resolve({ scope: asked, models: ids.map((id) => ({ id })) }),
              fail: reject
            });
          });
        }
      },
      () => ({
        getItem: (key) => disk.get(key) ?? null,
        setItem: (key, value) => void disk.set(key, value),
        removeItem: (key) => void disk.delete(key)
      }),
      () => world.now
    );
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  const visible = (lists: ModelLists, item: ModelProfile) => lists.get(item).models?.map((model) => model.id) ?? null;
  return { disk, waiting, world, start, settle, visible };
}

describe("ModelLists：先给存着的，再按需更新", () => {
  it("并发打开只取一次，重启后直接用存着的，刷新失败不丢旧列表", async () => {
    const { waiting, world, start, settle, visible } = setup();
    const service = profile();
    let lists = start();
    const both = Promise.all([lists.open(service), lists.open(service)]);
    await settle();
    waiting.shift()!.reply(["current"]);
    await both;
    expect([visible(lists, service), world.requests]).toEqual([["current"], 1]);

    lists = start();
    await lists.open(service);
    expect([visible(lists, service), world.requests]).toEqual([["current"], 1]);

    const failed = lists.refresh(service);
    await settle();
    waiting.shift()!.fail("offline");
    await failed;
    expect([visible(lists, service), world.requests]).toEqual([["current"], 2]);
    expect(lists.get(service)).toMatchObject({ loading: false, error: "offline" });

    const refreshed = lists.refresh(service);
    await settle();
    waiting.shift()!.reply(["current", "next"]);
    await refreshed;
    lists = start();
    await lists.open(service);
    expect([visible(lists, service), world.requests]).toEqual([["current", "next"], 3]);
  });

  it("过期以后先给旧的，同时到后台更新", async () => {
    const { waiting, world, start, settle, visible } = setup();
    const service = profile();
    const lists = start();
    const first = lists.open(service);
    await settle();
    waiting.shift()!.reply(["current"]);
    await first;
    world.now += 24 * 60 * 60_000;
    const again = lists.open(service);
    await settle();
    expect(visible(lists, service)).toEqual(["current"]);
    expect(lists.get(service).loading).toBe(true);
    waiting.shift()!.reply(["next"]);
    await again;
    expect(visible(lists, service)).toEqual(["next"]);
  });

  it("改了地址以后，旧地址迟到的回答不影响新的，也不会盖掉存着的", async () => {
    const { waiting, world, start, settle, visible } = setup();
    const a = profile();
    const b = profile({ baseUrl: "https://b.example/v1" });
    const lists = start();
    const slow = lists.open(a);
    await settle();
    const quick = lists.open(b);
    await settle();
    waiting.find((item) => item.url === b.baseUrl)!.reply(["bravo"]);
    await quick;
    waiting.find((item) => item.url === a.baseUrl)!.reply(["alpha"]);
    await slow;
    expect(visible(lists, b)).toEqual(["bravo"]);

    const restarted = start();
    await restarted.open(b);
    expect([visible(restarted, b), world.requests]).toEqual([["bravo"], 2]);
  });

  it("同一地址换了账号就重新取，上一个账号的不再显示，迟到的也丢掉", async () => {
    const { waiting, world, start, settle, visible } = setup();
    const service = profile();
    const lists = start();
    const first = lists.open(service);
    await settle();
    waiting.shift()!.reply(["private-one"]);
    await first;
    const late = lists.refresh(service);
    await settle();

    world.key = "two";
    const second = lists.open(service);
    await settle();
    expect(visible(lists, service)).toBeNull();
    waiting.shift()!.reply(["private-one", "late"]);
    await late;
    expect(visible(lists, service)).toBeNull();
    waiting.shift()!.reply(["private-two"]);
    await second;
    expect([visible(lists, service), world.requests]).toEqual([["private-two"], 3]);
  });

  it("第一次查账号的结果晚到，不能覆盖第二次已经拿到的列表", async () => {
    const pending: ((value: string) => void)[] = [];
    const lists = new ModelLists({
      modelScope: () => new Promise((resolve) => pending.push(resolve)),
      listModels: async () => ({ scope: "two", models: [{ id: "private-two" }] })
    }, () => null);
    const service = profile();
    const early = lists.restore(service);
    const late = lists.open(service);
    pending[1]("two");
    await late;
    pending[0]("one");
    await early;
    expect(lists.get(service).models).toEqual([{ id: "private-two" }]);
  });

  it("还在查账号时就清除了服务，不再向它发请求", async () => {
    const { world, start, settle } = setup();
    const service = profile();
    const lists = start();
    const opening = lists.open(service);
    lists.forget(service.id);
    await settle();
    expect(world.requests).toBe(0);
    await opening;
  });

  it("连接文件在请求期间换了账号，旧答复不能显示或存盘", async () => {
    const { waiting, world, disk, start, settle, visible } = setup();
    const service = profile({ provider: "compatible", connectionFile: "fixture.json" });
    const lists = start();
    const slow = lists.open(service);
    await settle();
    world.key = "two";
    waiting.shift()!.reply(["private-one"]);
    await slow;
    expect([visible(lists, service), disk.size]).toEqual([null, 0]);
    const next = lists.open(service);
    await settle();
    waiting.shift()!.reply(["private-two"]);
    await next;
    expect(visible(lists, service)).toEqual(["private-two"]);
  });

  it("核实连接文件时暂时隐藏列表，换账号后即使刷新失败也不显示原列表", async () => {
    const { waiting, world, start, settle, visible } = setup();
    const service = profile({ provider: "compatible", connectionFile: "fixture.json" });
    const lists = start();
    const first = lists.open(service);
    await settle();
    waiting.shift()!.reply(["private-one"]);
    await first;
    const slow = lists.refresh(service);
    expect(visible(lists, service)).toBeNull();
    await settle();
    expect(visible(lists, service)).toEqual(["private-one"]);
    world.key = "two";
    waiting.shift()!.fail("offline");
    await slow;
    expect(visible(lists, service)).toBeNull();
  });

  it("切走再切回同一账号，最早的刷新不覆盖新结果", async () => {
    const { waiting, world, start, settle, visible } = setup();
    const service = profile();
    const lists = start();
    const slow = lists.open(service);
    await settle();
    world.key = "two";
    await lists.restore(service);
    world.key = "one";
    const fast = lists.open(service);
    await settle();
    waiting.pop()!.reply(["new"]);
    await fast;
    waiting.shift()!.reply(["stale"]);
    await slow;
    expect(visible(lists, service)).toEqual(["new"]);
  });

  it("清了密钥或删掉服务，内存里和存着的都清掉，迟到的回答也写不回来", async () => {
    const { disk, waiting, start, settle, visible } = setup();
    const service = profile();
    const lists = start();
    const opened = lists.open(service);
    await settle();
    waiting.shift()!.reply(["current"]);
    await opened;
    expect(disk.size).toBe(1);
    const late = lists.refresh(service);
    await settle();
    lists.forget(service.id);
    expect([visible(lists, service), disk.size]).toEqual([null, 0]);
    waiting.shift()!.reply(["late"]);
    await late;
    expect([visible(lists, service), disk.size]).toEqual([null, 0]);
  });
});
