<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**AI に、あなたの実機を使わせよう。iPhone も Android も。**<br>
USB で Mac につなぎ、Skydive や Claude Code、Codex に任せます。マウスでも操作できます。

<a href="https://github.com/francize/agent-mobile/releases/latest"><img src="https://img.shields.io/github/v/release/francize/agent-mobile?label=release&amp;color=2f6fed" alt="最新バージョン"></a> <img src="https://img.shields.io/badge/iPhone-iOS%2018%2B-2f6fed" alt="iPhone, iOS 18+"> <img src="https://img.shields.io/badge/Android-8%2B-2f6fed" alt="Android 8+"> <a href="https://agentmobile.run/ja/mcp"><img src="https://img.shields.io/badge/MCP-Claude%20Code%20%C2%B7%20Codex-2f6fed" alt="MCP"></a> <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-2f6fed" alt="AGPL-3.0"></a>

[**Mac 版をダウンロード**](https://github.com/francize/agent-mobile/releases/latest) · **Windows 版もまもなく** · [公式サイト](https://agentmobile.run/ja/) · [クイックスタート](#クイックスタート) · [MCP の設定](https://agentmobile.run/ja/mcp) · [プライバシー](docs/privacy.ja.md)

[English](README.md) · [简体中文](README.zh-CN.md) · **日本語**

<a href="https://agentmobile.run/ja/#virtual"><img src="docs/media/virtual-screen.webp" width="100%" alt="右はスマホで小説を読んでいる画面。左の仮想画面では、Skydive と Claude Code が順に WeChat を開いてメッセージを送ります"></a>

**0.0.3 の新機能：Android の仮想画面。** スマホで小説を読む間に、AI が別の画面で WeChat のメッセージを送ります。<br>
<sub>実機の録画です。操作の部分は 2〜3 倍速です。<a href="docs/android.md#虚拟屏与多屏输入mac-实验功能">実験的な機能です。条件と制限を見る</a>（中国語）</sub>

</div>

## できること

<table>
<tr>
<td width="50%" align="center" valign="top"><a href="https://agentmobile.run/ja/skydive"><img src="docs/media/skydive.ja.webp" width="300" alt="iPhone に向かって ToDo の追加を頼むと、Skydive がメモを開き、項目を作って書き込みます"></a><br><b>ひとこと頼む。</b>Skydive が画面を見て操作します。</td>
<td width="50%" align="center" valign="top"><a href="https://agentmobile.run/ja/mcp"><img src="docs/media/claude-code.webp" width="100%" alt="Claude Code が iPhone でフリーボードを開き、黄色いアヒルを描いて文字を入れます"></a><br><b>Claude Code や Codex に任せる。</b>タップ、文字入力、アプリの追加、ログの確認まで。</td>
</tr>
<tr>
<td align="center" valign="top"><img src="docs/media/iphone.webp" width="240" alt="トラックパッドをなぞると iPhone のページがめくれ、iPhone に触れるとパソコンの画面も動きます"><br><b>iPhone は画面オンのまま。</b><a href="https://agentmobile.run/ja/features">純正機能との違い</a></td>
<td align="center" valign="top"><img src="docs/media/android.webp" width="240" alt="トラックパッドをなぞると Android のスマホが動き、スマホをなぞるとパソコンの画面も動きます"><br><b>Android もぴったり。</b>ミラーリングにアプリは不要</td>
</tr>
</table>

## クイックスタート

**1. アプリを入れる。** `arm64`（Apple シリコン）か `x86_64`（Intel）を[ダウンロード](https://github.com/francize/agent-mobile/releases/latest)し、「アプリケーション」に入れます。まだ Apple の公証を受けていません。ブロックされたら、「システム設定」→「プライバシーとセキュリティ」で「このまま開く」をクリックします。アプリの表示は英語と中国語です。

**2. スマホをつなぐ。** iPhone は「デベロッパモード」、Android は「USB デバッグ」をオンにしてケーブルでつなぎ、アプリの案内に沿って進めます。中国語：[iPhone の画像つき手順](docs/iphone-setup.md) · [Android](docs/android.md)

**3. AI に任せる。** <kbd>⌘</kbd><kbd>K</kbd> を押して、Skydive にしてほしいことを伝えます。または、次のコマンドでエージェントにつなぎ、エージェントを再起動します。

```bash
claude mcp add --scope user agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
codex mcp add agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
```

続けて、こう頼みます。

```text
スマホのメモを開いて、「帰りに果物を買う」と書いて。
```

MCP で iPhone を操作するには、先に [Runner](docs/runner.md)（中国語）を入れます。Android では不要です。

| | 必要なもの |
| --- | --- |
| Mac | macOS 15 以降、Apple シリコンまたは Intel。Skydive は macOS 26 以降 |
| スマホ | iPhone（iOS 18 以降）または Android 8 以降。仮想画面は Android 16 以降を推奨 |
| Skydive | [Skydive を使える ChatGPT アカウント](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows)。ほかの機能では不要 |

## 使う前に

- **操作は確認なしで実行されます。** 支払いやパスワードは任せず、メッセージの送信にも気をつけてください。パソコン上のスマホの画面をクリックすると止まります。
- **画面の送り先**：自分で操作するときは USB だけを通ります。Skydive では OpenAI に、エージェントでは通常そのモデルの提供元に送られます。
- **仮想画面は実験的な機能です。** これまでの確認は、主に OPPO の 1 機種（Android 16）です。WeChat での文字入力は WeChat 8.0.79 だけに対応しています。

[プライバシーの詳しい説明](docs/privacy.ja.md)

### デベロッパディスクイメージ

Mac から iPhone を操作するときに使う、Apple のシステムコンポーネントです。ミラーリングだけなら不要です。アプリに表示されたら「Install」をクリックします。うまく入らないときは、iPhone を再起動してもう一度試してください。Xcode 27 がないときは、確認のうえで [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage) から約 20 MB をダウンロードします。署名のため iPhone のチップ ID が Apple に送られ、この通信は暗号化されません。iOS 26 以前では、iPhone を再起動するたびに入れ直します。

## さらに詳しく

- **使う**：[対応環境](https://agentmobile.run/ja/compatibility) · 中国語：[Android と仮想画面](docs/android.md) · [MCP のツール](docs/mcp.md) · [検証記録](docs/verification.md)
- **開発する**（中国語）：[ソースからビルド](docs/development.md)。`make run` が最初に必要なツールを調べます。スマホがないときは `make demo` · [アーキテクチャ](docs/architecture.md) · [プロトコル](docs/protocol.md) · [操作の設計](docs/design.md)
- **フィードバック**：[Issue](https://github.com/francize/agent-mobile/issues) · [@Huaibro](https://x.com/Huaibro)

## ライセンス

[AGPL-3.0-only](LICENSE)。条件に従えば商用でも使えます。非公開製品への組み込みや OEM 配布は[商用ライセンス](LICENSING.md)をご覧ください。v0.0.2 以前には引き続き MIT が適用されます。第三者のコンポーネントは [NOTICE.md](NOTICE.md) にあります。このプロジェクトは OpenAI、Anthropic、Apple、Google とは関係ありません。
