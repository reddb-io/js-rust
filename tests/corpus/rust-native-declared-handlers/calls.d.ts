export type Unary<T> = { request: T; cancelled: boolean };
export type Stream<T> = { read: () => T; cancelled: boolean };
export type Reply<T> = (value: T) => void;
export type Handler = ((call: Unary<any>, reply: Reply<any>) => void)
    | ((call: Stream<any>, reply: Reply<any>) => void)
    | ((call: Unary<any>) => void)
    | ((call: Stream<any>) => void);
export type Table = { [key: string]: Handler };
export declare function invoke(handlers: Table): void;
