import { readFile } from "node:fs/promises";
readFile("js-rust-deliberately-missing-native-file", { encoding: "utf8", flag: "r+" });
