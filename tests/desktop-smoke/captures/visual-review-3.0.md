# Chronos 3.0 視覺審閱

Windows release 執行檔經隔離工具擷取真實 PNG。設計判準採用 Vienna Secession 的色彩、字級、分組和間距。逐張檢查內容就緒、文字截斷與重疊、狀態和色彩可辨性，以及可識別本機的資料。

## 發現

- H1 [run.live.en.dark.1100x700.png] 側欄: New wish 原本截字，現可完整顯示 -> fixed dfba718e
- H2 [wishes.live.en.dark.1100x700.png] 區段標題: 英文單字間距在先前修正後已改善，計數仍緊貼文字，例如 RUNNING1 與 DONE2 -> open
- H3 [run.live.en.dark.1100x700.png] 圖譜: Astra、Argon、裁決與研究說明移到避開節點的位置 -> fixed b1ba440d
- H4 [research.live.en.light.1100x700.png] 研究首頁: 顯示一則工作區狀態與一個開啟資料夾表單，返回按鈕縮為連結，研究側欄會選取 -> fixed a757e436
- H5 [settings.live.en.dark.1920x1200.png] 資料存放位置: 先前 da7d6c4d 將願望編輯器的真實路徑改成示範路徑，大尺寸的設定畫面仍顯示本機隔離暫存目錄 -> open
- H6 [run.live.zh-TW.dark.1100x700.png] 擷取: 以 content_ready 等待取代 first_frame 後的固定延遲，實際顯示清單、圖譜與總覽 -> fixed 836d829f
- H7 [mini.live.zh-TW.light.1920x1200.png] Mini 擷取: 遵守自動隔離定位，review-0 的監視器沒有回報隔離違規 -> fixed a16e7f04
- H8 [paper.live.en.dark.1100x700.png] Paper 擷取: paper/live 已註冊且可擷取 -> fixed 30d195d1
- M1 [wishes.live.zh-TW.dark.1100x700.png] 願望標題: 第二行可讀，過長標題受到兩行限制 -> fixed 6a0f34e7
- M2 [run.live.en.dark.1100x700.png] 檢查清單: Failed 1 在 1100×700 獨自換到第二列 -> open
- M3 [usage.live.en.dark.1100x700.png] 模型名稱: 顯示完整短名 Sonnet -> fixed 96075f8d
- M4 [run.live.en.dark.1920x1200.png] 配額列: 顯示已知視窗與並行數，未知 Hydrogen/Flash 和 Argon 用量省略 -> fixed 96075f8d
- M5 [composer.live.en.dark.1920x1200.png] 進階研究: 說明 Argon 每輪審閱 -> fixed 721218f6
- H11 [paper.progress.live.en.dark.1100x700.png] Paper 子目標: 初始取得的多個階段畫面相同，目標沒有帶出對應階段 -> open
- H12 [research.map.live.en.light.1100x700.png] Research 子目標: Map 和首頁完全相同，五個子目標仍停留在未開啟研究的資料夾表單，沒有顯示各頁籤的研究內容 -> open
- H13 [dialog.composer.live.en.dark.1100x700.png] Composer 目標: Dialog Composer 與 Composer 在同一個空白狀態開啟，差異來自背景動圖 -> open
- M11 [paper.readiness.live.en.light.1920x1200.png] Paper 版面: 返回和 Choose 按鈕填滿各自橫列，右欄的進度、變更、預覽和期刊缺少間距與層級 -> open
- M12 [composer.live.en.dark.1100x700.png] 進階研究卡片: 表單的可見區域切斷第二行說明，且沒有持續可見的捲動提示 -> open
- M13 [run.live.en.dark.1920x1200.png] 看板卡片: 最後一行文字越過卡片下框 -> open
- M14 [usage.live.zh-TW.light.1920x1200.png] 警告: 建議前綴顯示成原始 Markdown 星號，英文版也有相同情況 -> open
- M15 [memory.live.en.dark.1100x700.png] 詳情: 窄尺寸切掉正文結尾，沒有省略提示，寬尺寸可讀全文 -> open
- M16 [dialog.control.live.zh-TW.dark.1100x700.png] 控制對話框: 事件紀錄收合時，按鈕列下方保留約 280 像素的空白 -> open
- M17 [run.live.zh-TW.dark.1100x700.png] 總覽: 空間不足且顯示看板時省略即時卡片 -> recorded: AM-2026-11-24-185 依 3.1 項目 live cards outrank the board for overview room
- M18 [dialog.interjection.live.zh-TW.dark.1100x700.png] 執行摘要: 介面語言為繁體中文時，階段名稱仍顯示 Building -> open
- M19 [settings.live.en.light.1920x1200.png] 主要按鈕: 淺色主題的深金背景配深色字，設定選取項和 Paper 按鈕的文字難以區分 -> open
- M20 [session.live.en.dark.1100x700.png] 即時工作階段: 顯示已連線及控制權狀態，畫面中央的記錄區全空且沒有空白說明 -> open
- M21 [research.exports.live.en.dark.1100x700.png] 匯出: 提示說此版本沒有記憶功能，但側欄提供記憶頁。文字需說明限制的是研究匯出目的地 -> open
- M22 [paper.live.zh-TW.dark.1100x700.png] 狀態與估算: 中文介面顯示 NeedsCheck、Estimated、Review 和 Demo preview 等英文或內部標記 -> open
- L1 [mini.live.en.dark.1100x700.png] 標題列: 釘選圖示對比度低 -> recorded: 圖示仍可辨識，控制項位置不變
- L2 [memory.error.en.dark.1920x1200.png] 錯誤頁: 重試按鈕橫跨內容區，與短標籤比例不稱 -> recorded: 仍可辨識且可操作
- L3 [wishes.empty.en.light.1920x1200.png] 空白狀態: 提示區內部置中，整組靠在頁面左上方，與用量空白狀態的置中方式不同 -> recorded: 說明與新增願望按鈕清晰可辨

- M23 [storage/live/zh-TW/dark/1100x700] breakdown: category names and fixture items are English in zh-TW, item labels are centered away from their group totals, and there are no visible row boundaries -> open
- M24 [chat/live/zh-TW/dark/1100x700] conversation: the live case shows a blank history without an empty-state explanation, and Send and Promote stretch across the entire viewport away from the text entry -> open
- M25 [quick/live/zh-TW/dark/1100x700] task: the unlabelled empty editor shows no live task, and Start and Review lack a cue for which operation is available -> open
- M26 [plaza/live/zh-TW/dark/1100x700] discussion: the live discussion is an unexplained blank panel with identical zero costs and no participant turn -> open
- L4 [routine/live/zh-TW/dark/1920x1200] editor: short schedule fields and Back expand across the entire two-column-width canvas -> recorded: spacing polish for a later visual pass

- M27 [research.sources.live.zh-TW.dark.1100x700.png] 來源表列: review-1 開啟實際專案後，太長的來源摘要會換行並與下一列重疊 -> open
- M28 [research.dataset.live.en.dark.1920x1200.png] 資料集結果: review-1 的驗證文字和資料列超出可見寬度，列內操作間距不足 -> open
## 覆蓋紀錄

- case paper/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case paper.progress/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case research/live/en/light/1100x700 e6a215e92fc1c296fd38a3a4ad9201ed9a5a2b823cb98f184ca803c78b03ca34 H12

- case research.map/live/en/light/1100x700 e6a215e92fc1c296fd38a3a4ad9201ed9a5a2b823cb98f184ca803c78b03ca34 H12

- case research.sources/live/en/light/1100x700 97b98e4d763a471dc852683642f423cb83bf89cbe2d1c37cfd33f03a6e5a271a H12

- case wishes/live/zh-TW/dark/1100x700 1ccbe7c993486878ea2609deae2ab915eaddeb6fe90be8650834224732259f31 ok

- case wishes/live/en/dark/1100x700 ecc4b17c0afdd6649a8a0bbfc47f214a30b8deca985a2566eeae0f512efe038e H2

- case run/live/en/dark/1100x700 aa75d6d86838e828737734727add8867fc3e9073c3ed3a0030ca925d599cdac8 M2

- case usage/live/en/light/1100x700 f5b622cce618a875682af163a28b5b8b687c4c47f3be44b4bcd1195a64385415 ok

- case composer/live/en/dark/1100x700 09cb73b7f76c246c0646afa2c61d08d93f8138d12adca4453c6881b158ec9fca M2,M12

- case dialog.composer/live/en/dark/1100x700 63965e9d04d15346d769ee1a4670f85bd0853b46fe67efbbc2acb4cb2747430c H13,M2,M12

- case settings/live/en/dark/1100x700 9e288b19db0aa309eea2010ea1325d5979a432eb469898c7aed8f29df6225c2d ok

- case paper.readiness/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11

- case paper.preview/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case mini/live/zh-TW/light/1920x1200 da3326bc8d45860870eb2894fbf9707653f4dd5b5707fd3686699f1f3eab4637 L1

- case mini/live/en/dark/1100x700 98e0153a899a98f45297eb2c62c8f3e79c81cc0f131cc1cdebe34bd3c2772989 L1

- case run/live/en/dark/1920x1200 628133ce969dff7beac6eb318f3cecec5823a0480c03262d4e4da4b92939af86 M2,M13

- case usage/live/zh-TW/dark/1920x1200 17329db0a7c613585522244e1a01bd473ef92b268231e7c48dfa303e161f42b8 M14

- case run/live/zh-TW/dark/1100x700 69eeb1b7d4f29e1f10108d78b909dfa7ac63a79cdd6883453cc53e8d175d29c3 M2

- case run/live/zh-TW/dark/1920x1200 6983306da956f96062ca6a5cdd11e89c6e32c6bfb155e536f638479ad7704f7e M2,M13

- case run/live/zh-TW/light/1100x700 6c93fdf30f737e05cea8859c58921c1c67e5459fe698c1a862220ba9c14d08e6 M2

- case run/live/zh-TW/light/1920x1200 7e554c2f51ae12a1a7f9353516dee7bd3632b2709f1824509515bec6cf6ec75b M2,M13

- case run/live/en/light/1100x700 14b5dd4dded64ebc94894266d6f0707a3f840496547b675b915b942037cf48a4 M2

- case run/live/en/light/1920x1200 c13b3f6c1431e2a97c70bb1f6bf188f81a0713ea12b16e0b488eedef3242dc4d M2,M13

- case run/empty/zh-TW/dark/1100x700 a1795139275ae5aceca6c2f0858ff4df19d143321df57cf8f585c59ddf392393 ok

- case run/empty/zh-TW/dark/1920x1200 24313ace91bbfb03430fb57d6e45c42f337648405fcf232f7acc902c43f060c9 ok

- case run/empty/zh-TW/light/1100x700 f575eace155ba834c20508c0c0db46a72ad496b11bc724b5c704af887adf4fcb ok

- case run/empty/zh-TW/light/1920x1200 3fd5e4679a96844088e12d01e03311dea2765da53f875fa295d765e2cf106a72 ok

- case run/empty/en/dark/1100x700 3dd1e5414c8ca7319f024d489a32404cdc0cf1e0b46072fc2a49b01364252b64 ok

- case run/empty/en/dark/1920x1200 bfc1f9c90bf5b8ee4512682d89bef4fb42f1f6e460d1093152e5bbba09e81d66 ok

- case run/empty/en/light/1100x700 23a00e28c0647f1cf3df8072766563eb9039e40f8fe544bbd3489d7f3b9b35c8 ok

- case run/empty/en/light/1920x1200 072c9fceb7027c6db59f710785bc9df780a17b1a8a828145da4f5ce5212d309a ok

- case run/error/zh-TW/dark/1100x700 6a228abe3f586a821b6635de724f6b7ebf12c0e02217b74e3a7e7af5d2cbcbe6 L2

- case run/error/zh-TW/dark/1920x1200 6bc395348aa99305a2b2fdec4e54b39ebe143c8e918de61e87e593e237f26e53 L2

- case run/error/zh-TW/light/1100x700 0c3fc470346fb18664118a3146c900714f6a3d69113f3115719a4b121f378890 L2

- case run/error/zh-TW/light/1920x1200 b1a0d172ee91461e6c4fb5cce0e74adc4c63f1927ce9e0bc6824ac47e48f0f61 L2

- case run/error/en/dark/1100x700 9da8f675dd637aafe1df936e6c64e2908e5b40c845c5141f2cc22bd8ccef082d L2

- case run/error/en/dark/1920x1200 f741dde9a6063b8e66f3efa53b2e1d60093fd4d34e4d40e05daa2282eec564a6 L2

- case run/error/en/light/1100x700 42e0dda9cf46c689215e00c597f09bc672c3a8a94aca712bccbcb3ffc12106b0 L2

- case run/error/en/light/1920x1200 8920f83fccf1e069da7823e40f087ab153bfacb635b76de3c964ff755227a8ff L2

- case memory/live/zh-TW/dark/1100x700 2bc09cf225a0e5509d793da2a9ad72bf8bf109c936c33ab33f8185b7110f4b3d M15

- case memory/live/zh-TW/dark/1920x1200 1b371c405de309b62fe3248a55e21017f1fb94102ba95ff63711885635815b88 ok

- case memory/live/zh-TW/light/1100x700 24ad380c2093751bc12bd173194e3f2cf0f3946e7964fe2f91f4b839d40182dc M15

- case memory/live/zh-TW/light/1920x1200 cf80b57212a3d4f7d0820a9c42d4f652154d5abefcf681e051f4a4053d3c6dc3 ok

- case memory/live/en/dark/1100x700 e6f4f34635cd35e040d28467cff69c1ec42642c40d0385a05d15e36a4c92e69c M15

- case memory/live/en/dark/1920x1200 c764d8ac1b744a685abc24d431186c8d47266d93fb1fe55cbaa3cb757ccb8aea ok

- case memory/live/en/light/1100x700 3de0adcdd8d36456abf3a0e39b0b9dc4f591ad2f6c50c66af3f2cb7afa5fd9e6 M15

- case memory/live/en/light/1920x1200 68d5422570aa00e4dab4828ad8685612d7334ba95db9ec9d0a5bb582e171d5d1 ok

- case memory/empty/zh-TW/dark/1100x700 d451b01a670138be3408e0d7613327fb4ffc6a8dea50cabf01df0030c697024a ok

- case memory/empty/zh-TW/dark/1920x1200 3c1fa536b3b711130bc3c64a2607c07d2dcb24a67ee29e45a15bc84605cf2666 ok

- case memory/empty/zh-TW/light/1100x700 0ed32f4b8b59b661937a21e8c6a3ba7733b7f2a11b1e8fe7da14ffe43025bd6d ok

- case memory/empty/zh-TW/light/1920x1200 cbde273a63c6690e8bcd9bf45dd863b138747b67b91418f0a32bbd54fe58fe86 ok

- case memory/empty/en/dark/1100x700 fb828d7d061f3a5b67004c447d833c007f11dace857185df8fc8d168dcf6ab6b ok

- case memory/empty/en/dark/1920x1200 ba210f9b62ee9a6a5b9b35b6fc06e0a8645d02066edba0cbf18f9ee6a5c0bb4a ok

- case memory/empty/en/light/1100x700 fa073038f4415b41b996f742cda90e1440565d4f4f15e035394f4a0ec31166dd ok

- case memory/empty/en/light/1920x1200 3a22d7cb635f0a58d586981ab81122785d2f0cfdf5f419f345dc04270eb50f7d ok

- case memory/error/zh-TW/dark/1100x700 b119a4d2b26252ee474b78191c8009b2a03292b8a42531b942c4a20fb5542dca L2

- case memory/error/zh-TW/dark/1920x1200 479f328648e0058c96ccc77414c6e70e8c62440988c6a53ad045cb8fd7bdcd2a L2

- case memory/error/zh-TW/light/1100x700 4ecc6bd15d86edff2d7e833390deaf99b42f23ea0773953ae24469f7504169a3 L2

- case memory/error/zh-TW/light/1920x1200 54f5af644200862f789498320d1483cb3d6a28dad4d948d64459116cdca12e37 L2

- case memory/error/en/dark/1100x700 116c508fe798003a84f4fc132649e6a71ba7a685a8ae9f3f27639a03690f2d92 L2

- case memory/error/en/dark/1920x1200 a55b5bbfdd93d7adcb780ccb04e53c4c587fd520ee41a59c5fe45e1b5a777a00 L2

- case memory/error/en/light/1100x700 b9baaac5f17a76834379ba885492cd782184ad3d8e285e8ebb18b3b23ea4798b L2

- case memory/error/en/light/1920x1200 4fad68858095ec6d89237ba5cecec38633bdff35cb2199b0a331017c2fa736d0 L2

- case usage/live/zh-TW/dark/1100x700 3d38ba81a63d0d79940f7aefa5a8d56fcd8e9cd7acb822d2e4daafc2295e185c ok

- case usage/live/zh-TW/light/1100x700 f8124c8f98a4421a77a55e39658fc3e27a140c21fc08b5f0ba3fde43210e4651 ok

- case usage/live/zh-TW/light/1920x1200 b4886be2e0e36634c559038416a8027d1996d404d73b7b9d98364e8ddadd5027 M14

- case usage/live/en/dark/1100x700 c78db2953c28ba80d662574a203ef9bd0290880346ab4a209aaf6d7319bc6670 ok

- case usage/live/en/dark/1920x1200 6bec4228ea18c6b55fa7a9e4fe2d4cf2b0636c4ed8b7a5551cbb3e1cc86b6061 M14

- case usage/live/en/light/1920x1200 f32b53c094c6a1aedd48caa50343ba5e5fdb83d16f9e7649c6f4456aacdb9902 M14

- case usage/empty/zh-TW/dark/1100x700 cfb768fe6864f71c525c9098ba07811635225e661fbaa4a61217d11a18f5786a ok

- case usage/empty/zh-TW/dark/1920x1200 7e7617b0ac81aa72b9a78dbe7e20ea796f9e9850a774dde0af767c765f1fcd8e ok

- case usage/empty/zh-TW/light/1100x700 1a13b9d4fbd5014a372bc3d316c83154875af961b00927d5110a9419e659a5f4 ok

- case usage/empty/zh-TW/light/1920x1200 ee7eb24a50cfb895b9b257a0e1575f4cd9cc76a9e97635e424768ea4020c93ac ok

- case usage/empty/en/dark/1100x700 a505ea51af5dc7882f2e52ca0ede3bc32a4fe876ff63b265ef63f7921446057f ok

- case usage/empty/en/dark/1920x1200 1840d74c80a7047aa6da34ada604bbf1db435bcb8450b87526af3a56571a2ffb ok

- case usage/empty/en/light/1100x700 e446ddce44a9c083e0bf4f679ea36812ac80c93c548b2dfd4109de9fc8333284 ok

- case usage/empty/en/light/1920x1200 65efeead607d412da162c7f5200eaa9862d6129f6863d33b4e9fc17fff02b224 ok

- case usage/error/zh-TW/dark/1100x700 a90c6b7de2dc5ba4c6e7b35d337830c9e3551eedfbdbd5cef31d1f6564b764de L2

- case usage/error/zh-TW/dark/1920x1200 4c731a846c504ad3214b2ff6528c94d10513cb967c580ae5c14f6e33785480de L2

- case usage/error/zh-TW/light/1100x700 a67d045dbdb7ab76b284aa4cd2738104e6d9b363aeeddf81456700f1c98b23eb L2

- case usage/error/zh-TW/light/1920x1200 4cf5ab77ad6a275191914791376918658d50f7be44aafe51ec41b4ce1c02978d L2

- case usage/error/en/dark/1100x700 96d782c57e74d3b27f2255b4e198a5ce85298d54e0f49095dbdd1ca74111f529 L2

- case usage/error/en/dark/1920x1200 2163d076be6cbd2a66b14044b09841d26c2e3141f6c3c6ee218d1141f4a5c769 L2

- case usage/error/en/light/1100x700 c05490f0090fab43684a3f1cfb0be8b54540834bf2c3c4a4655db13abb734d92 L2

- case usage/error/en/light/1920x1200 6d4a07b02bc933561841cbb37eb8f2a074056f5994465f73a187768b0625d386 L2

- case palette/live/zh-TW/dark/1100x700 ff9f2a68ccddeedb5c79ddfa1b576f005a1a4d4bda184924352db6c3efa01ca0 ok

- case palette/live/zh-TW/dark/1920x1200 a3e5ddb5de13d46c2b0df4f5a0174646ea47ae8ac0dc7764d232ef1cf93b42b5 M2,M13

- case palette/live/zh-TW/light/1100x700 d26855545e4232fbb36fc86bd0dec6ddf1627a2e0eee9f8657aa1c50ab8734b0 M2

- case palette/live/zh-TW/light/1920x1200 5c50540917b1bb7bd1cbf8ac1d6d835da19146aa3ce7a2af6cd30fcfaace9f1e M2,M13

- case palette/live/en/dark/1100x700 b76d11cf7354b8d6bbb18b3a5e3740474e0bcefe64557cc096a851a4ffb8f943 M2

- case palette/live/en/dark/1920x1200 8409b53a845456f9e9454c1585f871c2dcd5f0c73019ed53ba746cf92de6c9a4 M2,M13

- case palette/live/en/light/1100x700 3a42e214ddbc3134a8ddec356caac95ab8e37e89e791dbef94c547a6d821b50e M2

- case palette/live/en/light/1920x1200 32be6fdfe50bb453090c1d4dbd3479809ddd59785379c732b9e7b3ed91f86773 M2,M13

- case composer/live/zh-TW/dark/1100x700 fee233c791c9d03d35569b322a9692cdb95e6c0d79ed1601604b965e8dfdca87 M2,M12

- case composer/live/zh-TW/dark/1920x1200 9ec42b4ca33c86f47bedc5c02ff3bab5ab4dfc505d03f1ceb219d92903b67d65 H13,M2,M13

- case composer/live/zh-TW/light/1100x700 bf45411cd6536a83429ff97ae2c8e8cda9976b9d9b94aa70aa40961919a5d6b0 H13,M2,M12

- case composer/live/zh-TW/light/1920x1200 03ac0d1ea9e0239157726939efa4ced8d5705fde4a4441d16456f3f6bf2534de H13,M2,M13

- case composer/live/en/dark/1920x1200 d4b3570a029c1892cb16f1d4e4b55369689387d4ea2e8de28e686cbeafa2659e H13,M2,M13

- case composer/live/en/light/1100x700 10c71d8f889a03af7dde59589b2d6b0a8c0e78c02e36c78ea2a0af8c41e70b83 H13,M2,M12

- case composer/live/en/light/1920x1200 8855f3e0a56e62853b383d69bb3ab79d606da027fdbbd62a629d5b6cb7c02716 H13,M2,M13

- case dialog.close/live/zh-TW/dark/1100x700 2905bbc6d9105a757cd5bb360e7402fefe9035d84f7a95f8dcf496a4aa45eea0 M2

- case dialog.close/live/zh-TW/dark/1920x1200 5647b01a793e661e716b53f63d85786f9dd149a388922bddea770449cd0b66c4 M2,M13

- case dialog.close/live/zh-TW/light/1100x700 4c1c9694207bf64d66f4841f226385e0e50b7a0d751085995288d0a70c75ea49 M2

- case dialog.close/live/zh-TW/light/1920x1200 53a9b19c94bca56633ef688df5667f570cde9f1953badaa0c73364e304832ba4 M2,M13

- case dialog.close/live/en/dark/1100x700 9129b7622c746cf80d98a5d5a487ab2bf06245c994686b3ebcf8718b11888f39 M2

- case dialog.close/live/en/dark/1920x1200 786cd1be36cca4829b40f4c9f2c3f56c69afe2d3dafb1c4456048fbf29ef5988 M2,M13

- case dialog.close/live/en/light/1100x700 3d6dfdb682b4dabcd451054e9a865b091256eca1a3008ab035a8007eec6ee721 M2

- case dialog.close/live/en/light/1920x1200 4f2d986e83d41a1b76acdb9bc2d174ac2e52c7bc7bc0eea273dc46e786b4975f M2,M13

- case dialog.control/live/zh-TW/dark/1100x700 4d8e17eb48cfa335a468cc8cab5fcd5426acf84e2bd6bc1902833f4eeb45ad1b M2,M16

- case dialog.control/live/zh-TW/dark/1920x1200 2d43d93bf9c4cc5891fd1d8a22b4319a019bafee50ddcc4bf8a315ef1f2a1d17 M2,M13,M16

- case dialog.control/live/zh-TW/light/1100x700 9f686f7e38b0e9e31840067274e661ed13cf746961e3109303a33265e01f273d M2,M16

- case dialog.control/live/zh-TW/light/1920x1200 4c3752d4d45b96d7bfad0ebef7470fe641aec30974db273216c67169a2f7c365 M2,M13,M16

- case dialog.control/live/en/dark/1100x700 8dc4b71d405408cc9dcb14d4ed754ee3f1170b73b7733b88de162697e2d984b7 M2,M16

- case dialog.control/live/en/dark/1920x1200 458c9ff3a4353b1ce656b721f14c26b76ccb76ca20f61dfdb2ee74aaccccc86d M2,M13,M16

- case dialog.control/live/en/light/1100x700 60d99a6182dc9cab2ca5c9c5b368b1c19c0a0686d1c57d91edc4f279e3ac4fd1 M2,M16

- case dialog.control/live/en/light/1920x1200 8f84b3691177c8725eecd9b9cf4752f9caf49bef6351184c482adda5e767b87c M2,M13,M16

- case dialog.interjection/live/zh-TW/dark/1100x700 2e13c77d5b77e8ad951140e5c6b1b5c7d8de61abb08bfb9107800c5fe3b47423 M2,M18

- case dialog.interjection/live/zh-TW/dark/1920x1200 ffb4a7c6090209e6e5f0f4200e2877c55fbd2bf3675895a738fcf206fc08bbcd M2,M13,M18

- case dialog.interjection/live/zh-TW/light/1100x700 f1dbb6e480c66f2f534f25786b2cd1407c1a9a6102728b3790aaa4eb7120a4a7 M2,M18

- case dialog.interjection/live/zh-TW/light/1920x1200 1fd2a3c543704320628fa4647785ae3e0c2271174d0c0a7e4ef367d86ad20a60 M2,M13,M18

- case dialog.interjection/live/en/dark/1100x700 02edf4d634f8f6ed2c73baad4bb5bcae4b0ed8aba83b8420983b6482b892620f M2

- case dialog.interjection/live/en/dark/1920x1200 118958ad6dd374d1e26e75c88bf6f1a899af5a6a338713ba242a52b8a2e877ab M2,M13

- case dialog.interjection/live/en/light/1100x700 7b7c286ceb8f8ddc96705f1084718f400931262591233bb311336b6e77e85dc8 M2

- case dialog.interjection/live/en/light/1920x1200 be33e4d6ffe74688f8902b83cd35ebc2ea3d9eab6068a213a37cf4acbae56104 M2,M13

- case dialog.composer/live/zh-TW/dark/1100x700 8ef808e6ca43265bebe5c5db00c8737eaa62fae1039d0a29dfa3ba5f3f147f75 H13,M2,M12

- case dialog.composer/live/zh-TW/dark/1920x1200 816c87946f818ca9c0d31274b48c0f17e7e5f7eefdc7d5b9abdb0bba96b30d7e H13,M2,M13

- case dialog.composer/live/zh-TW/light/1100x700 fd6154eb84360ed18915931af8b5e19c7b45e2f5f634eff305899b8c60b66065 H13,M2,M12

- case dialog.composer/live/zh-TW/light/1920x1200 fad3f148d480f029f8c8283d4e4201bfdf6b08ab81346825c850e7480b7cb676 H13,M2,M13

- case dialog.composer/live/en/dark/1920x1200 a916da2dc3cba104f683b6eaa65a851592cbabb60b4d6bb095269b211383143d H13,M2,M13

- case dialog.composer/live/en/light/1100x700 7895c92d61ee1792aa272191e58676c323c7b033ca9afad9f6991be9acb45232 H13,M2,M12

- case dialog.composer/live/en/light/1920x1200 44a5be4b24f19cbccbc1125b9ec7c2c64cedb1e31d033ac84d440fa74167642a H13,M2,M13

- case dialog.evolve/live/zh-TW/dark/1100x700 1d4e0b7f922768a036e74aabece3a58c8f48ab7b2e49f4e7b6963475b4950cd1 M2

- case dialog.evolve/live/zh-TW/dark/1920x1200 a2d2e8bdeb853d8acea7fb7ba94d9366d7a19544afb725c226df0fd5f8437a5f M2,M13

- case dialog.evolve/live/zh-TW/light/1100x700 d7572afce6e11392b4e2f7a7fdc482082f9b175c6cc96c015f03a059a0212f40 M2

- case dialog.evolve/live/zh-TW/light/1920x1200 b4816086a5f55515c41171c65278650404ecb3b1e0da2e4b52206f881e427a00 M2,M13

- case dialog.evolve/live/en/dark/1100x700 11bd3a9c4f7acf4dce6ab4c4f516c9a25f9e2c31b5879c841234e387492fc09a M2

- case dialog.evolve/live/en/dark/1920x1200 c2e873d3dcc88ec21e82bece2ae6ad60bbade0ebb7ea1d317d02be2e6f93427c M2,M13

- case dialog.evolve/live/en/light/1100x700 c1c21ea1c7346262145d55f28cc1c9ad0b7e133bb70f5f914909266d2fef56bb M2

- case dialog.evolve/live/en/light/1920x1200 6f8b9b7c6a6c697027e3c6f931c008963e6af2dcf4337af88f5b0d3e18092f54 M2,M13

- case wishes/live/zh-TW/dark/1920x1200 e0d186a76d351a0df5a5fbbd1787e67810402a0f50d44507cd02aeb9f9fcacd9 ok

- case wishes/live/zh-TW/light/1100x700 8b46ab8590850e18c12d98bfc4eb8e90e63e5fd5cd824b4ba023070e49207a5b ok

- case wishes/live/zh-TW/light/1920x1200 2a69630fa4aac1578c05df1c65324fa8eb138712b3e641f7e58ca916e9282e93 ok

- case wishes/live/en/dark/1920x1200 37845bc99b6b36b0194290b6006071058ccc518f8edadc73f4f08fe441b67e11 H2

- case wishes/live/en/light/1100x700 d8248a7eaac7e42e8ce4945cd348282644b30f1d3325e956c6096942100d91fb H2

- case wishes/live/en/light/1920x1200 59232ce88269211be04f4dee1790685cf5fd82f183163a9ed60f6636d9b3cb20 H2

- case wishes/empty/zh-TW/dark/1100x700 b182b86ced9ead84cbe91d75c6c8d9ad6d5f7a543c1f8d72382711e46b8cb2ab L3

- case wishes/empty/zh-TW/dark/1920x1200 a69f2388f7c319a34cf9da3c3506ee754698e161854d78789169599822673272 L3

- case wishes/empty/zh-TW/light/1100x700 ec51b2804a2ca5d642faa66144585fc712135e6cec4ba518d24e0820b9cde656 L3

- case wishes/empty/zh-TW/light/1920x1200 087241efd0d5c92800f408d698e5ef15089eba8ccc7e52df62eb879239547da5 L3

- case wishes/empty/en/dark/1100x700 6002ffd006f079b535f34ce919db81b356820e656f1e655ced2b44597777d90c L3

- case wishes/empty/en/dark/1920x1200 88620969c77cf752b69128a826784a79eb92f323694bab30346fd4ec66f97b70 L3

- case wishes/empty/en/light/1100x700 ebf1be2c01b671cb17938ed05d96b0521b543a7b08d2d65af13bb04539f073bb L3

- case wishes/empty/en/light/1920x1200 df9fa4832b67f8219f05f39e7114c8b3591bdd12d931d8704666dec6d5663970 L3

- case wishes/error/zh-TW/dark/1100x700 55596ff30857fee4b0ec7f6024885c10a990e7f4f1e2c7d9fc2f9580bba277ee L2

- case wishes/error/zh-TW/dark/1920x1200 ed6121da4f6e19dc0a29fc7eab731821bae97b66ad83df1dd1da904bed0d2201 L2

- case wishes/error/zh-TW/light/1100x700 611aa74733ea5fc506150a20067da735f84968401a53b289e313d6f3a540661e L2

- case wishes/error/zh-TW/light/1920x1200 2d54babd6627a56e9d140c75da7c5bea3dd27280a7d973083daf7680f6b63c40 L2

- case wishes/error/en/dark/1100x700 0611b9ab6186bb6223420272508efd9650d1ed5b6b75b735b347cce6fb6566e4 L2

- case wishes/error/en/dark/1920x1200 df1c43b98de76f91021394138b6bc7aa1347a318f4ac41a0228069bf1820d4c0 L2

- case wishes/error/en/light/1100x700 673d81145f0345896b2bddaa14aa172ba8a4bf1ea8504424f91f600311a5b081 L2

- case wishes/error/en/light/1920x1200 90a4e55bda29129a7b7cf7ed9c02b988a02008c8957394b1c1adb1e12970c7b6 L2

- case mini/live/zh-TW/dark/1100x700 7b44690818ade7352c6f0cf9ad0689c343d3dfb1fc0fe084903f971942500df9 L1

- case mini/live/zh-TW/dark/1920x1200 7b44690818ade7352c6f0cf9ad0689c343d3dfb1fc0fe084903f971942500df9 L1

- case mini/live/zh-TW/light/1100x700 da3326bc8d45860870eb2894fbf9707653f4dd5b5707fd3686699f1f3eab4637 L1

- case mini/live/en/dark/1920x1200 98e0153a899a98f45297eb2c62c8f3e79c81cc0f131cc1cdebe34bd3c2772989 L1

- case mini/live/en/light/1100x700 7d3b90be6283a6c9536aa7356db39a8c50314ebb6adfcc937a1602a97035e556 L1

- case mini/live/en/light/1920x1200 7d3b90be6283a6c9536aa7356db39a8c50314ebb6adfcc937a1602a97035e556 L1

- case focus.graph/live/zh-TW/dark/1100x700 72e47dd6f35974103903839959cb75dfc36069d5b442bdc78c4a9975b4c316ab ok

- case focus.graph/live/zh-TW/dark/1920x1200 7ee0be011fe0a36914032c1525f3a584fcf144219aeca4ace60d6091b1c8177a ok

- case focus.graph/live/zh-TW/light/1100x700 e2eebdb816bd58adb449b01402b0c1e943ab0a6c1bf0c6c68cad9b2394fa006d ok

- case focus.graph/live/zh-TW/light/1920x1200 3381ef900756bfcf9a248c31c58b301d09e797dff7d7800a151d88ce0a28efdf ok

- case focus.graph/live/en/dark/1100x700 df7621175b91489b8f0c1b2ebdb93614865ca958abceb345c96dd0d09274af09 ok

- case focus.graph/live/en/dark/1920x1200 6821a3856c7388724c07bed5baed6a560a6f3a7349c91fb120cda4604774b750 ok

- case focus.graph/live/en/light/1100x700 1f5cb80eb580643704593c7331c2ccb34bdcf99c6f080fc0ace7fb94563e4a31 ok

- case focus.graph/live/en/light/1920x1200 29435e8c0538abbc6ae62c6abb41b00e27f6c65488123b61a73a4bdf4c951db2 ok

- case focus.checklist/live/zh-TW/dark/1100x700 4f2d6957d459b2932bc2538dcfb32b8cdb0400a57f5e4f993873abe7156bde88 ok

- case focus.checklist/live/zh-TW/dark/1920x1200 7a8215a21c5ef1ac1d0511075b952b022e728e404bd0dea2c23d3b8907a0803a ok

- case focus.checklist/live/zh-TW/light/1100x700 1b9dc428b2446f7c2a6a91ec986c9f645e50b2f25e17bd2559c6d00f6801b690 ok

- case focus.checklist/live/zh-TW/light/1920x1200 2fe590004a5c21497bbb29b1207e60b03c348495122dc5029b859a6138a078dd ok

- case focus.checklist/live/en/dark/1100x700 af5e45081c062fbda83b33c1640bed125a0c915d97810aa8802afdd844110e6d ok

- case focus.checklist/live/en/dark/1920x1200 e1cf4f2a0ff0dfd4ddc9f299debe2f35ea3c7b4bacae7cc29f180c6f5ab52d62 ok

- case focus.checklist/live/en/light/1100x700 0df8b19ed9b4e61b4eacba2877a1b560bfdd188f36e79ef59231109328218b0b ok

- case focus.checklist/live/en/light/1920x1200 fa9c3655898b8491178b0df681aa470834108508780c968fdcf595dd0fedc77c ok

- case settings/live/zh-TW/dark/1100x700 5d5f496c272ea9a5fde5f5b56cf1d0f42ad3981e1ea6d62c6e87b4682d3c3a8b ok

- case settings/live/zh-TW/dark/1920x1200 a379555eb5c617980242a6a680dd35152b98b0a81c7d3fad633b528303721a7c H5

- case settings/live/zh-TW/light/1100x700 acc6e663c09fb95295c5a49cbee853ac53333a4daaedd9a58a67dd0cff0e88d7 ok

- case settings/live/zh-TW/light/1920x1200 6cc4f3bdd4b38fd8a235f1cb87ba479c9cc7fb0704f981ac911f7f711a67b48f H5,M19

- case settings/live/en/dark/1920x1200 7f76c11d15155313af8b861e680af106c502c599cd5cb4c0a268080e0e588c35 H5

- case settings/live/en/light/1100x700 e95ea1c31293b33120005c6986803431258d65d892a4d67f8f320b3805beed15 ok

- case settings/live/en/light/1920x1200 bbe8b39d1c48b99bc13ffac98396285716bf177ed1fa8dd04f43e52effa4fc72 H5,M19

- case session/live/zh-TW/dark/1100x700 a9ff81dd61c811073d0fe4867fe3afd27e3f58ce6a88117feece97826fe6ebb2 M20

- case session/live/zh-TW/dark/1920x1200 9cacc81933c4b32dddc0073afd1bf3c8a1f6910bbc2d23be17909807306ac188 M20

- case session/live/zh-TW/light/1100x700 0ea6d5a17e409f5e7a3e0492cabf76130addb5431796e4323a006fa5c87bba06 M20

- case session/live/zh-TW/light/1920x1200 1ecf8fb20de4213a8cb875b41294b043d2984b82b113978f08349e6fd50e277c M20

- case session/live/en/dark/1100x700 5ecf81c0e3fea88aee49e0fd7de606c8fc9362d61f7c2f7219c235892ca568d5 M20

- case session/live/en/dark/1920x1200 7339dbc538a2704a0fa70739448035c3e2edac230128275a9a455c0d4174819c M20

- case session/live/en/light/1100x700 3221483ffdcdcec431461e8727207058151b65edb60d73ff2d90dd27063fd9ab M20

- case session/live/en/light/1920x1200 7d6254f0098005efe02433a7251e190f7fd417afb4b8b253e40af5854832c87b M20

- case research/live/zh-TW/dark/1100x700 61fdd0a91fa6f9007dc2f3c9fabdeabb55bf63ab8a48ede767a4559e197df8b5 H12

- case research/live/zh-TW/dark/1920x1200 5fa6ad3b556850806523b8d0db349cde0cbdf0ff0c1f3ed4e3593391eaaa0966 H12

- case research/live/zh-TW/light/1100x700 0cafbf4d72bdcdc0ee6fb0fef2aaefe896604d909d27b56c20bd263c01b85869 H12

- case research/live/zh-TW/light/1920x1200 2be9d5a179cc93ccad2fe6d27f658f59d03a21f0b3a73492b3e9f9634cfac413 H12

- case research/live/en/dark/1100x700 7008c694341976231c7e07487b23505003ac186584cd3e9ec23bbe903ff1e3e4 H12

- case research/live/en/dark/1920x1200 e7a1096141b05deeafca1026acc867002e6da319b9fa70c99e44345e96d02f59 H12

- case research/live/en/light/1920x1200 7d543d5109eff17d8821f01b95bc7ca7640905bdbb5949990c0d3b1b204b0949 H12

- case research.map/live/zh-TW/dark/1100x700 61fdd0a91fa6f9007dc2f3c9fabdeabb55bf63ab8a48ede767a4559e197df8b5 H12

- case research.map/live/zh-TW/dark/1920x1200 5fa6ad3b556850806523b8d0db349cde0cbdf0ff0c1f3ed4e3593391eaaa0966 H12

- case research.map/live/zh-TW/light/1100x700 0cafbf4d72bdcdc0ee6fb0fef2aaefe896604d909d27b56c20bd263c01b85869 H12

- case research.map/live/zh-TW/light/1920x1200 2be9d5a179cc93ccad2fe6d27f658f59d03a21f0b3a73492b3e9f9634cfac413 H12

- case research.map/live/en/dark/1100x700 7008c694341976231c7e07487b23505003ac186584cd3e9ec23bbe903ff1e3e4 H12

- case research.map/live/en/dark/1920x1200 e7a1096141b05deeafca1026acc867002e6da319b9fa70c99e44345e96d02f59 H12

- case research.map/live/en/light/1920x1200 7d543d5109eff17d8821f01b95bc7ca7640905bdbb5949990c0d3b1b204b0949 H12

- case research.sources/live/zh-TW/dark/1100x700 8ac35705f3cc1a1bb59bc4c8ed99f407dcdec6459962fe89abdef450c0a88c47 H12

- case research.sources/live/zh-TW/dark/1920x1200 c98cb0efec7ad0ac8f83ad44896cc8ad67587f969b6db512f8699ca82e8fc9c6 H12

- case research.sources/live/zh-TW/light/1100x700 dd553544aed6bdc2f21f2e51bae6d3ddaff5ec087d44926a5dee7163be335d39 H12

- case research.sources/live/zh-TW/light/1920x1200 5abb627308879f1363a184067dbd7c9a5a3feb7ad898a6b37b10e821066ae407 H12

- case research.sources/live/en/dark/1100x700 9cd6366c9379d1f0d283f646f4f5b50d89565ce05057e834ec073a260c92726f H12

- case research.sources/live/en/dark/1920x1200 8cebf7dc39347a6ffae10f78fc2a607d61590adea030d4f199a21a5e7ef9da29 H12

- case research.sources/live/en/light/1920x1200 f2656984e07e0079c2a23b81c776967b8a919ae0e4ec1c0ce99f584752056883 H12

- case research.evidence/live/zh-TW/dark/1100x700 c320e9ab0589ab298cebd160b0ca51edfe1eb05ec9c89f8c15e0778cbbd65f45 H12

- case research.evidence/live/zh-TW/dark/1920x1200 7a66fb42bfc22d6bcd8ded428a3f150029f0c275aa5c1d143c388058b5123798 H12

- case research.evidence/live/zh-TW/light/1100x700 fade003701f722b50b7485930dcf570e8cc8d2b9bf9a8707b3ff93b9011bf7a1 H12

- case research.evidence/live/zh-TW/light/1920x1200 98f64694c3036f5a2b26cfec50cefb03626de865565f029c6a8d920b92b26be0 H12

- case research.evidence/live/en/dark/1100x700 152b782c75011a886bbb9370e6466d70211a214e57bd25263182ab7d644bc0a6 H12

- case research.evidence/live/en/dark/1920x1200 a8e618651815f3656a8dee4d0bf5108b862c2d2386d9870f19f04673967c8c82 H12

- case research.evidence/live/en/light/1100x700 2bc4924d4e213bcce3c9b5f64e1874c438a4863b46f744645dcda2e3c299ba74 H12

- case research.evidence/live/en/light/1920x1200 97a3e2d22d2a70111436889d087eba3455f7ad8c3d0b77dc1b056301b111b04d H12

- case research.dataset/live/zh-TW/dark/1100x700 bc4adfdbb67a0951e91ecb2295c35501577c4b553838f8991e7912fd1581323a H12

- case research.dataset/live/zh-TW/dark/1920x1200 3c6199b33e4b92cd54c6ebacd3a843d4e8e07e37c095f79288d1856ba4ff1078 H12

- case research.dataset/live/zh-TW/light/1100x700 2d7db9ea04ccdb8221e22e48a16c5d41dc6f1026d58910a45e30b38e83064f68 H12

- case research.dataset/live/zh-TW/light/1920x1200 7136b80ef2438c92b279c753817f6615d593ef5bfc8994748cdacbd9e812ab3b H12

- case research.dataset/live/en/dark/1100x700 55a62c5bbc141ad2bc0e0c81ceceee2edf3e76057b806ffe93ed199871ee607a H12

- case research.dataset/live/en/dark/1920x1200 f526195cb76e965717a552f02ca8b89dfe8a6519f222dd656ed3bab3b444c2d2 H12

- case research.dataset/live/en/light/1100x700 e216de57cb8ab5fa8040309786312fa56f6da1e5f83a3d09ccd0e056aa32d81a H12

- case research.dataset/live/en/light/1920x1200 e36db90560ca6b3a01553fa3c2c286cb76992cba03e79d311d66e781531f02f6 H12

- case research.exports/live/zh-TW/dark/1100x700 b46fcff7d85bdb3cfe9f03dae9c0a56444d97156976fbe9d5257d420cee5f390 H12,M21

- case research.exports/live/zh-TW/dark/1920x1200 5e0041448b8ace40e943155b39ab501acf170bad88e815cd699299624ac982b2 H12,M21

- case research.exports/live/zh-TW/light/1100x700 50b963d38bf12ef9d2d4f07e784c618b27ff4cf1432f50f04e1fbc50cfb18b15 H12,M21

- case research.exports/live/zh-TW/light/1920x1200 fddffb388fba6e833e08d49694ac179f903e1c1da7f71db218bd011240fad7bf H12,M21

- case research.exports/live/en/dark/1100x700 eb655fb786e710b0129ee02dc473df628504b471f6aa145ab653c26675d85d67 H12,M21

- case research.exports/live/en/dark/1920x1200 77459cbc9510dcaa76e3be5c0e093061117062e4486d491e0d6d9e300603789e H12,M21

- case research.exports/live/en/light/1100x700 e3aab060267b46c0fabac5850d816450fadedabb365240c3e32227e16b7b2541 H12,M21

- case research.exports/live/en/light/1920x1200 cc101d421d590d7ff3d320d170d1471d958a346261661d65cf33618044fa4219 H12,M21

- case paper/live/zh-TW/dark/1100x700 ca7d7c5e51a88f5604d93d56a0487057892d9efefd66466bc941121e395274b1 H11,M11,M22

- case paper/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case paper/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11,M19

- case paper.form/live/zh-TW/dark/1100x700 b2c24f682a72f08fb3f999a325feec1ba423c8e396121199ae02a631a233dd87 H11,M11,M22

- case paper.form/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper.form/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper.form/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper.form/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case paper.form/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper.form/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case paper.form/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11,M19

- case paper.shortlist/live/zh-TW/dark/1100x700 b2c24f682a72f08fb3f999a325feec1ba423c8e396121199ae02a631a233dd87 H11,M11,M22

- case paper.shortlist/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper.shortlist/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper.shortlist/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper.shortlist/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case paper.shortlist/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper.shortlist/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case paper.shortlist/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11,M19

- case paper.estimate/live/zh-TW/dark/1100x700 b2c24f682a72f08fb3f999a325feec1ba423c8e396121199ae02a631a233dd87 H11,M11,M22

- case paper.estimate/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper.estimate/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper.estimate/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper.estimate/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case paper.estimate/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper.estimate/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case paper.estimate/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11,M19

- case paper.progress/live/zh-TW/dark/1100x700 b2c24f682a72f08fb3f999a325feec1ba423c8e396121199ae02a631a233dd87 H11,M11,M22

- case paper.progress/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper.progress/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper.progress/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper.progress/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper.progress/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case paper.progress/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11,M19

- case paper.changelog/live/zh-TW/dark/1100x700 b2c24f682a72f08fb3f999a325feec1ba423c8e396121199ae02a631a233dd87 H11,M11,M22

- case paper.changelog/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper.changelog/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper.changelog/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper.changelog/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case paper.changelog/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper.changelog/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case paper.changelog/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11,M19

- case paper.preview/live/zh-TW/dark/1100x700 b2c24f682a72f08fb3f999a325feec1ba423c8e396121199ae02a631a233dd87 H11,M11,M22

- case paper.preview/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper.preview/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper.preview/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper.preview/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper.preview/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case paper.preview/live/en/light/1920x1200 19589c330da94c982ed8f50d983df13d5f2eb258d34b0218392a8992558bf060 H11,M11,M19

- case paper.readiness/live/zh-TW/dark/1100x700 b2c24f682a72f08fb3f999a325feec1ba423c8e396121199ae02a631a233dd87 H11,M11,M22

- case paper.readiness/live/zh-TW/dark/1920x1200 87f181eb7e9d9439bd20f7fd2e15f800392f67592f7a362419a8b564c08040f2 H11,M11,M22

- case paper.readiness/live/zh-TW/light/1100x700 8aa39ed4d0f2cb1acd5681e5b9ef8bc66086f9139d65c14b793dba6eb4588752 H11,M11,M19,M22

- case paper.readiness/live/zh-TW/light/1920x1200 971da632a0d47e281a207391981364c8cbed85dd99bc20bc6ac6cc0fe1c59731 H11,M11,M19,M22

- case paper.readiness/live/en/dark/1100x700 bdd9bcb8f727aa3b0e1d7d1fb310836e56f264947dc764538b315d95ba4011ce H11,M11

- case paper.readiness/live/en/dark/1920x1200 c0b5d890e7d60a690296445086def43d78f1c96e09c8242a988dd2045ac7ec37 H11,M11

- case paper.readiness/live/en/light/1100x700 36ae39c1fbdf949c596d6cc32596d23c742b5ca85278e204346396286425d361 H11,M11,M19

- case storage/live/zh-TW/dark/1100x700 f8b7a30e2a4e964a7aca342ff1a47bd7532c7594e4c15314a5d648ff220e4d88 M23

- case storage/live/zh-TW/dark/1920x1200 e923b0b9a89ecfaf54e59d6ebd832b232e03db03a2fe09253b792bd9a4fa8949 M23

- case storage/live/zh-TW/light/1100x700 cfb441c2faaabaa837687a2a903ee3a9edda9ebd38598413b178f058c9b052b7 M23

- case storage/live/zh-TW/light/1920x1200 cbb0214f049b02b14f16d214cddbd971989525ae3351e16b6aad53b5a032d888 M23

- case storage/live/en/dark/1100x700 07a3052d93bfaf989acb2ebde05e6ac8ec2296e77d8606c2c28da864f4820271 M23

- case storage/live/en/dark/1920x1200 2e2d12e2d103dadb29fc2aabcba3f4ce54c92e705c3055e0af5a4b6ed8e06258 M23

- case storage/live/en/light/1100x700 3c4f1160d99576c18d553df4ea868aee2d5be36ffa56d1d98ad7eeb6a85449c4 M23

- case storage/live/en/light/1920x1200 b3f5330267427ff7adca8a5c626e09e82e0b1a7e40c566031de9cf7a8727f9cd M23

- case chat/live/zh-TW/dark/1100x700 42caafe45b5dd15f1b40900cd88224451bb0e06c302b1232682684a9214c0914 M24

- case chat/live/zh-TW/dark/1920x1200 fe871c1e539b024fe35a7c568dee76835354c36dc37cb78e935bf845cd866c52 M24

- case chat/live/zh-TW/light/1100x700 023a17c2516b426568ef7eb2c33231050fdade8542c8dc0c1d368e686de2762e M24

- case chat/live/zh-TW/light/1920x1200 b7f279c2c1bb45d47dea7fff2905cedcbbdedc161c869215c59f59e3e84273d0 M24

- case chat/live/en/dark/1100x700 eceab01da16ca6a430711160c3e889ee7ae73283f3399a3cac9ab1b0034c219e M24

- case chat/live/en/dark/1920x1200 1bae09b1d642cc69f18b6172714bb1e2083b76247c0d9082fda35ec2c7533fb1 M24

- case chat/live/en/light/1100x700 8f6fbfa97d5b5269330ff682291f8f5cdfc9f43344107159bad88c3d55031fda M24

- case chat/live/en/light/1920x1200 174173db8e68cceed649944a27e2eb84becbde00de9ab08631680cca41a1fffd M24

- case quick/live/zh-TW/dark/1100x700 c2f84441bdeedf39906d09af998c58db9c7e3f28f7dd424742ccc1170a2a16bb M25

- case quick/live/zh-TW/dark/1920x1200 5b4666aae7dd85721a273c439b1be1a238f2f1ecf463e27a84f89942fd7e4b93 M25

- case quick/live/zh-TW/light/1100x700 6c6e51676b551c8189ee2d823eb638bc1fc1165ec3b40bd1b04aae135978e160 M25

- case quick/live/zh-TW/light/1920x1200 b5b03cbdd5a04c118729e23355902bcaeeb85781a2d826b07f8665a86300c257 M25

- case quick/live/en/dark/1100x700 8a8ba1af04b18bebc3aaf40b5bb0f7dc5c077b8230c5cad26e4a9100f7a68aaf M25

- case quick/live/en/dark/1920x1200 efe482f0d563104408dc4907f51a5d5812510b1769e7624966ac7123534d0c43 M25

- case quick/live/en/light/1100x700 e75cff10c1651e41531fca2f60cc33ee136e98e72e8d5c5148fc7683c9be3178 M25

- case quick/live/en/light/1920x1200 8b9815703471959981309d536785e11f7904d9ad634efe816312ce03e076871b M25

- case plaza/live/zh-TW/dark/1100x700 eb6a038afee175d1f06ed49b1bce701ba531374eb38257d3e76c4f7c883adb7f M26

- case plaza/live/zh-TW/dark/1920x1200 73f40c2575020099f5bc3b1e9aa1a02b5e5785e553832cecc22cf8b0f693356e M26

- case plaza/live/zh-TW/light/1100x700 b755234e8f31e290bfef7b804e2ced9b2ae7c0436fb21098ab0825aafa09e4bb M26

- case plaza/live/zh-TW/light/1920x1200 60f23bc2884c76a1914482e40db8f9aff55452baac675de9b786a40c6d2b121f M26

- case plaza/live/en/dark/1100x700 33f290459e03ae062c0a907fbad1c5c342cf76b42acf102b405a1501c2bfc3a7 M26

- case plaza/live/en/dark/1920x1200 2b376d5cd17b947a3f6588132f5ae55ae257d09b686d84a715120db3e3f0c72e M26

- case plaza/live/en/light/1100x700 f8fbd65b5f616b121ddb5066449e9ad9fbea88a50e9d2cf0c39d421b3d00f8cb M26

- case plaza/live/en/light/1920x1200 ab9dcd2df450f4c4744084d5b9dc16fb3bd95bf8f9c8c0c4fc69d14f595eeebf M26

- case routine/live/zh-TW/dark/1100x700 c06158a8e351a41cc728360635a98415426fa7150dda88d585da4f3075b4ed61 ok

- case routine/live/zh-TW/dark/1920x1200 c5138bbc67498938223ac8fbcd9e2862a14d7dad6b5d16d8d989f30fc1932254 L4

- case routine/live/zh-TW/light/1100x700 4750b05f3c870eb835ab18bf65eb4ee2b2ca23d386cf3befc94d8777ad15a22d ok

- case routine/live/zh-TW/light/1920x1200 e43b1dbec6f31b6edb6b1374bd0530ba76680745c87c33f70ecf7cb0bb2da62c L4

- case routine/live/en/dark/1100x700 b28daf28f4de4a539fe6a8eb2c6f8b283efea7d0f6e0779702f92e4a6131298b ok

- case routine/live/en/dark/1920x1200 03d9ff89715232377dea0f91b594357ae48c3300230f01586e72ae62b6fbd3fd L4

- case routine/live/en/light/1100x700 2d8b456dc8d2094d2ac6a438e718c47a0004f3113b5037c5a967dab7a51bdc41 ok

- case routine/live/en/light/1920x1200 ccf3b7f157468d52d7bf87f0738f7d81d1ca25993446bd544b3e2dba005f6937 L4
