# Agent Questions

> 协议：见 `CLAUDE.md` 与伞仓 `docs/template/AGENT-QUESTIONS.md`。
> `to: main` 由用户转发主 agent；`to: PLAN` 由本仓 PLAN agent 回答后提醒用户转发 TODO agent。
> 规则：blocking: yes 必须停；回答必须回写 PLAN/TODO/decisions，不能只留在问答文件。
> 新问题 id 带仓前缀（Q-<repo>-001 / Q-root-001）；旧 Q-001 仍可用。
> 问题状态：open=待回答；answered=已回答（提问方必须应用结论并 close）；closed=已关闭；canceled=作废；applied 仅用于旧/手写文件（有 resolution 但没有显式状态）。只 answer 不 close，问题会一直未闭合。

