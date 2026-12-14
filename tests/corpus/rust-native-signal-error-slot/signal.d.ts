export declare function createSignal<T>(value: T): [() => T, (next: T | ((prev: T) => T)) => void]
