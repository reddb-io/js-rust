function collect(x) { return x || [] }
export function Text(props) {
  return { type: 'text', props: { ...props }, children: [] }
}
export function Box(props) {
  return { type: 'box', props: { ...props }, children: collect(props.children) }
}
