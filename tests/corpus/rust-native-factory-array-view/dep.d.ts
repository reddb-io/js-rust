type Widget = { type: string, props: { color: string }, children: Widget[], key?: string }
export declare function Text(props: { color: string }): Widget
export declare function Box(props: { color: string }): Widget
