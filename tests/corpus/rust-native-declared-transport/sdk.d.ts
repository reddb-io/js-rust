export interface Transport {
  sessionId?: string;
  onmessage?: (value: string) => void;
  setVersion?(value: string): void;
  start(): Promise<void>;
  close(): Promise<void>;
}
export declare class Pipe implements Transport {
  onmessage?: (value: string) => void;
  start(): Promise<void>;
  close(): Promise<void>;
}
export declare class Protocol {
  protected current?: Transport;
  connect(transport: Transport): Promise<void>;
  transport(): Transport | undefined;
}
export declare class Client extends Protocol {
  connect(transport: Transport): Promise<void>;
}
