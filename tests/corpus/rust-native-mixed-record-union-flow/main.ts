import { flag } from "./flag.js";

interface Options {
  path: string;
  fallback?: Options;
}
interface Config {
  service?: boolean | string | Options;
}
interface Extended {
  service?: boolean | string | Options | { enabled: boolean; path?: string };
}

function accept(config: Extended): void {
  const value = config.service;
  if (typeof value === "object") {
    console.log("path", value.path);
  } else {
    console.log("value", value);
  }
}

function make(config: Config): { config: Config } {
  return { config };
}

function forward(original: Config): void {
  const result = make(original);
  const config = result.config;
  accept({ service: config.service });
}

forward({});
forward({ service: flag() });
forward({ service: "/string" });
forward({ service: { path: "/record" } });
