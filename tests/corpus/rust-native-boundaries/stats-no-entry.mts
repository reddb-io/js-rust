// @ts-nocheck
// @rust-only
// @no-engine
import { statSync, lstatSync } from "node:fs";
console.log(statSync("missing-native-stats-probe", {throwIfNoEntry:false}));
console.log(lstatSync("missing-native-stats-probe", {throwIfNoEntry:false}));
console.log(statSync(".", {throwIfNoEntry:false})?.isDirectory());
console.log(lstatSync(".", {throwIfNoEntry:false})?.isDirectory());
