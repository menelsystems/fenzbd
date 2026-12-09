import { useParams } from "@tanstack/react-router";
import { CONFIG_SECTIONS, isConfigSection } from "./registry";

export function ConfigSectionPage() {
  const { section = "general" } = useParams({ strict: false });
  const Section = CONFIG_SECTIONS[isConfigSection(section) ? section : "general"].component;
  return <Section />;
}
