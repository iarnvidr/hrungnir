# Explain the sort used by Fetch posts and Refresh

Non-blocking LOW from strict review `40afa487` on Hrungnir PR #41. Outside #41's frozen scope.

After an abandoned Top request, the retained rows correctly show Hot. Fetch posts uses the saved Top default; Refresh uses the applied Hot sort. The adjacent buttons do not explain this difference. Add a hint when applied and saved sorts differ; keep expired-cursor recovery on the applied sort.
