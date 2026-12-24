declare module "*.toml" {
  const messages: Record<string, Record<string, string>>;
  export default messages;
}
