import type { ReactNode } from "react";
import { ScrollViewStyleReset } from "expo-router/html";
import { API_BASE_URL } from "@/lib/apiBaseUrl";

const DESCRIPTION = "청년 정책, 장학금, 생활 혜택을 내 조건에 맞춰 찾아요.";

// The page every web export file starts from: expo-router's own, in Korean and
// with a general sharing preview. The title is components/WebTitle.web.tsx.
export default function Html({ children }: { children: ReactNode }) {
  return (
    <html lang="ko">
      <head>
        <meta charSet="utf-8" />
        <meta httpEquiv="X-UA-Compatible" content="IE=edge" />
        <meta name="viewport" content="width=device-width, initial-scale=1, shrink-to-fit=no" />
        <meta name="description" content={DESCRIPTION} />
        <meta property="og:type" content="website" />
        <meta property="og:site_name" content="마지미" />
        <meta property="og:title" content="마지미" />
        <meta property="og:description" content={DESCRIPTION} />
        <meta property="og:locale" content="ko_KR" />
        {/* The main site serves the icon (apps/web/public); a preview needs a full address. */}
        <meta property="og:image" content={`${API_BASE_URL}/mazimi-app.png`} />
        <ScrollViewStyleReset />
      </head>
      <body>{children}</body>
    </html>
  );
}
