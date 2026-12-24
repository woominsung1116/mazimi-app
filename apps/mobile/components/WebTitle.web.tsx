import Head from "expo-router/head";

/** The browser tab's title: the innermost focused screen's own, else the app's name (app/_layout.tsx). */
export default function WebTitle({ title }: { title?: string }) {
  return <Head><title>{title ? `${title} | 마지미` : "마지미"}</title></Head>;
}
