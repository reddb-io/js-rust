export declare function createSignal<T>(initial: T): [() => T, (next: T | ((prev: T) => T)) => void]
