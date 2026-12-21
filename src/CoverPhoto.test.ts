import { enableAutoUnmount, mount } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick } from "vue";
import CoverPhoto from "./CoverPhoto.vue";

const props = {
  source: "https://images.agency.be/first.jpg",
  title: "Garden house",
  language: "en" as const,
  loading: false,
};
let intersect: (visible: boolean) => void;
let observe: ReturnType<typeof vi.fn>;
let disconnect: ReturnType<typeof vi.fn>;

enableAutoUnmount(afterEach);
beforeEach(() => {
  observe = vi.fn();
  disconnect = vi.fn();
  vi.stubGlobal(
    "IntersectionObserver",
    vi.fn(function (callback: IntersectionObserverCallback) {
      const observer = { observe, disconnect } as unknown as IntersectionObserver;
      intersect = (isIntersecting) => callback(
        [{ isIntersecting } as IntersectionObserverEntry],
        observer,
      );
      return observer;
    }),
  );
});
afterEach(() => vi.unstubAllGlobals());

describe("cover photo visibility and fallback", () => {
  it("requests only after intersection and disconnects its observer", async () => {
    const wrapper = mount(CoverPhoto, { props });
    await nextTick();
    expect(observe).toHaveBeenCalledWith(wrapper.element);
    expect(IntersectionObserver).toHaveBeenCalledWith(expect.any(Function), {
      rootMargin: "200px",
    });
    expect(wrapper.emitted("request")).toBeUndefined();
    expect(wrapper.get("img").attributes("src")).toMatch(
      /^data:image\/svg\+xml,/,
    );
    intersect(false);
    await nextTick();
    expect(wrapper.emitted("request")).toBeUndefined();
    intersect(true);
    await nextTick();
    expect(wrapper.emitted("request")).toHaveLength(1);
    expect(disconnect).toHaveBeenCalledOnce();
    intersect(true);
    await nextTick();
    expect(wrapper.emitted("request")).toHaveLength(1);
  });

  it("requests the latest source when visible and requests a changed source once", async () => {
    const wrapper = mount(CoverPhoto, { props });
    await wrapper.setProps({ source: "https://images.agency.be/second.jpg" });
    expect(wrapper.emitted("request")).toBeUndefined();
    intersect(true);
    await nextTick();
    expect(wrapper.emitted("request")).toHaveLength(1);
    await wrapper.setProps({ source: "https://images.agency.be/third.jpg" });
    expect(wrapper.emitted("request")).toHaveLength(2);
    await wrapper.setProps({ loading: true, title: "Updated title" });
    expect(wrapper.emitted("request")).toHaveLength(2);
    await wrapper.setProps({ source: undefined, loading: false });
    expect(wrapper.emitted("request")).toHaveLength(2);
    expect(wrapper.text()).toContain("No photo provided");
  });

  it("shows a cached preview and falls back on image errors without a request loop", async () => {
    const wrapper = mount(CoverPhoto, {
      props: { ...props, preview: "data:image/jpeg;base64,fixture" },
    });
    intersect(true);
    await nextTick();
    expect(wrapper.emitted("request")).toBeUndefined();
    expect(wrapper.get("img").attributes("alt")).toBe(props.title);
    expect(wrapper.find(".cover-status").exists()).toBe(false);
    await wrapper.get("img").trigger("error");
    expect(wrapper.emitted("failed")).toEqual([[]]);
    const fallback = wrapper.get("img").attributes("src");
    expect(fallback).toMatch(/^data:image\/svg\+xml,/);
    expect(wrapper.get("img").attributes("alt")).toBe("");
    expect(wrapper.text()).toContain("No photo available");
    await wrapper.get("img").trigger("error");
    await wrapper.setProps({ loading: true });
    await wrapper.setProps({ loading: false });
    expect(wrapper.get("img").attributes("src")).toBe(fallback);
    expect(wrapper.emitted("request")).toBeUndefined();
    await wrapper.setProps({ preview: "data:image/jpeg;base64,replacement" });
    expect(wrapper.emitted("failed")).toHaveLength(1);
    expect(wrapper.get("img").attributes("src")).toBe(
      "data:image/jpeg;base64,replacement",
    );
    expect(wrapper.get("img").attributes("alt")).toBe(props.title);
    expect(wrapper.find(".cover-status").exists()).toBe(false);
    await wrapper.get("img").trigger("error");
    expect(wrapper.emitted("failed")).toEqual([[], []]);
  });

  it("never emits failed for placeholder errors before a preview, while loading, or with no photo", async () => {
    const wrapper = mount(CoverPhoto, { props });
    await wrapper.get("img").trigger("error");
    intersect(true);
    await nextTick();
    await wrapper.setProps({ loading: true });
    await wrapper.get("img").trigger("error");
    await wrapper.setProps({ loading: false, source: undefined });
    await wrapper.get("img").trigger("error");
    expect(wrapper.emitted("failed")).toBeUndefined();
    expect(wrapper.emitted("request")).toHaveLength(1);
    expect(wrapper.text()).toContain("No photo provided");
  });

  it("disconnects on unmount even when the cover has never been visible", () => {
    const wrapper = mount(CoverPhoto, { props });
    expect(disconnect).not.toHaveBeenCalled();
    wrapper.unmount();
    expect(disconnect).toHaveBeenCalledOnce();
    expect(wrapper.emitted("request")).toBeUndefined();
  });

  it("requests an already-visible cover again when its cached preview disappears", async () => {
    const wrapper = mount(CoverPhoto, {
      props: { ...props, preview: "data:image/jpeg;base64,cached" },
    });
    intersect(true);
    await nextTick();
    expect(wrapper.emitted("request")).toBeUndefined();
    await wrapper.setProps({ preview: undefined });
    expect(wrapper.emitted("request")).toHaveLength(1);
    await wrapper.setProps({ loading: true });
    await wrapper.setProps({ loading: false });
    expect(wrapper.emitted("request")).toHaveLength(1);
  });

  it("still requests previews when IntersectionObserver is unavailable", async () => {
    vi.stubGlobal("IntersectionObserver", undefined);
    const wrapper = mount(CoverPhoto, { props });
    await nextTick();
    expect(wrapper.emitted("request")).toHaveLength(1);
    await wrapper.setProps({ preview: "data:image/jpeg;base64,fixture" });
    expect(wrapper.emitted("request")).toHaveLength(1);
    expect(wrapper.find(".cover-status").exists()).toBe(false);
  });
});
