# Seshat Memory — Mémoire persistante à long terme

> Note de cadrage pour `seshat-runtime-rs` — 18 novembre 2026  
> **Statut :** architecture envisagée, non encore validée par prototype.

## 1. Vision

Créer un composant **`seshat-memory`**, écrit en Rust et indépendant des fournisseurs de LLM, qui permet aux agents de :

- Identifier les informations durables et utiles dans les conversations et les actions.
- Les conserver entre les sessions, même après redémarrage.
- Retrouver très rapidement les souvenirs pertinents à la demande ou automatiquement.
- Réduire le coût en tokens en n'injectant que le contexte nécessaire.
- Corriger, fusionner, versionner ou invalider les souvenirs obsolètes.
- Respecter les frontières entre utilisateur, agent, projet, workspace et organisation.
- Transformer, à terme, des expériences vérifiées en procédures ou **skills** réutilisables.

L'objectif n'est **pas** de modifier les poids du modèle après chaque conversation. La mémoire est externe au LLM et reste disponible lorsque l'utilisateur change de provider (OpenAI, Anthropic, Ollama, etc.). Le fine-tuning et l'apprentissage par renforcement sont des sujets distincts, éventuellement utiles plus tard, mais non nécessaires à cette fonctionnalité.

## 2. Catégories de mémoire

| Catégorie | Contenu | Exemple |
|---|---|---|
| **Sémantique** | Faits, préférences et habitudes durables | « Préfère des emails simples, directs et naturels. » |
| **Épisodique** | Événements, conversations, décisions et résultats | « Une décision d'architecture a été prise lors d'une session précédente. » |
| **Procédurale** | Méthodes de travail, instructions récurrentes | « Préserver les commentaires lors des modifications de code. » |
| **Projet** | Architecture, contraintes, conventions, historique | « Seshat Studio utilise Tauri + React. » |

Une même mémoire peut avoir des relations avec d'autres souvenirs. Il faut distinguer **fait explicitement déclaré**, **inférence du système** et **information issue d'une source externe**.

## 3. Cycle de vie d'un souvenir

```mermaid
flowchart TD
    A[Conversations, actions et outils] --> B[Memory Extractor]
    B --> C[Validation et politique de conservation]
    C --> D[Memory Consolidator]
    D --> E[(Memory Store)]
    E --> F[Memory Retrieval]
    F --> G[Context Builder]
    G --> H[Agent / LLM]
    H --> A
```

### Extraction

Après un tour ou un événement significatif, un processus peut analyser les échanges **de façon asynchrone** afin de détecter des candidats : préférences, décisions, faits durables, procédures et changements d'état. Cela évite de ralentir inutilement chaque réponse.

### Consolidation

Avant écriture :

1. Vérifier le scope et la provenance.
2. Chercher les souvenirs déjà existants sur le même sujet.
3. Éviter les doublons ; fusionner si pertinent.
4. Traiter les contradictions : nouvelle version, invalidation ou demande de confirmation.
5. Conserver l'historique utile et les dates de validité.

### Récupération

Selon la demande, utiliser une récupération directe par clé, une recherche lexicale, une recherche vectorielle ou une recherche hybride. Filtrer **avant** la récupération selon les permissions et le scope.

### Injection dans le contexte

Le `Context Builder` sélectionne les souvenirs les plus utiles selon la pertinence, la fraîcheur, la fiabilité et le budget de tokens. Les souvenirs récupérés sont **temporaires** : ils ne deviennent pas automatiquement des messages permanents de la session.

## 4. Éviter les doublons et l'encombrement du contexte

Distinguer trois espaces :

1. **Mémoire persistante** : base durable, source de vérité des souvenirs.
2. **Mémoire récupérée pour le tour** : résultats temporaires avec identifiants et provenance.
3. **Contexte actif** : messages récents, tâche en cours et sélection compacte de souvenirs.

Maintenir un registre des identifiants/versions déjà injectés dans le contexte actif, afin d'éviter leur réinjection inutile. Effectuer aussi une déduplication sémantique raisonnable.

**Attention :** le fait qu'une réponse reflète une préférence ne signifie pas que cette préférence est devenue inutile. Ne pas effacer un souvenir de la base simplement parce qu'il est implicite dans la réponse. La compaction doit préserver les instructions importantes et permettre de retrouver la provenance.

## 5. Accès rapide : stratégie en trois niveaux

| Niveau | Technique envisagée | Usage |
|---|---|---|
| **L1** | Cache RAM et accès par clé | Profil compact, préférences fréquentes, contexte courant |
| **L2** | SQLite + FTS5 + recherche vectorielle (`sqlite-vec` à évaluer) | Recherche locale parmi de nombreux souvenirs |
| **L3** | Recherche hybride avancée, relations, temporalité, reranking | Questions complexes sur des décisions et événements anciens |

Principes de performance :

- Ne pas appeler systématiquement un LLM pour décider de chaque recherche.
- Favoriser les clés structurées pour les préférences connues.
- Limiter les recherches aux scopes autorisés et pertinents.
- Mettre en cache les résultats, avec invalidation après mise à jour.
- Mesurer la latence de récupération, le coût en tokens et la qualité des rappels.

Pour le cloud, un backend PostgreSQL/pgvector pourra être évalué ultérieurement ; la première version peut rester **local-first**.

## 6. Modèle de données conceptuel

```json
{
  "id": "mem_001",
  "scope": { "type": "user", "id": "user_local_1" },
  "category": "semantic",
  "kind": "preference",
  "key": "email_writing_style",
  "content": "Préfère les emails simples, directs et naturels.",
  "origin": "explicit_user_statement",
  "confidence": 0.98,
  "source": { "session_id": "session_42", "message_id": "msg_187" },
  "status": "active",
  "valid_from": "2026-11-18T00:00:00Z",
  "valid_until": null,
  "supersedes": null,
  "created_at": "2026-11-18T00:00:00Z",
  "updated_at": "2026-11-18T00:00:00Z"
}
```

Champs à prévoir : identifiant, scope, type, contenu, provenance, statut, dates, version, relations, politique de rétention et permissions. Les scores de confiance sont des indications, **pas** des garanties de vérité.

## 7. Sécurité et contrôle utilisateur

- Isolation stricte des souvenirs entre utilisateurs, organisations, projets et agents.
- Permissions vérifiées lors de la lecture **et** de l'écriture.
- Interface pour consulter, modifier, désactiver, exporter et supprimer les souvenirs.
- Politique de conservation configurable ; ne pas mémoriser automatiquement secrets et données sensibles.
- Protection contre l'injection d'instructions : un texte récupéré d'un outil ou document n'est pas une instruction système.
- Traçabilité des sources et des changements.
- Possibilité de désactiver la mémoire ou certaines catégories selon l'utilisateur et le workspace.

## 8. Architecture Rust proposée

```text
seshat-memory/
├── crates/
│   ├── memory-core/           # Types, traits, scopes, permissions
│   ├── memory-store/          # SQLite, éventuellement PostgreSQL
│   ├── memory-retrieval/      # FTS, vecteurs, cache, reranking
│   ├── memory-extraction/     # Extraction via LLM ou règles
│   ├── memory-consolidation/  # Fusion, contradictions, versions
│   └── memory-context/        # Sélection, injection, déduplication
└── examples/
```

Ce découpage est **indicatif** : commencer avec moins de crates si cela simplifie le MVP. Le composant doit être réutilisable par `seshat-runtime-rs`, Seshat Studio, Seshat Knowledge et les autres applications.

## 9. Projets à étudier

### Références architecturales

- [Mem0](https://github.com/mem0ai/mem0) : extraction et rappel automatique de souvenirs.
- [Letta](https://github.com/letta-ai/letta) / MemGPT : gestion du contexte actif et de la mémoire d'archive.
- [Graphiti](https://github.com/getzep/graphiti) : relations, faits évolutifs et temporalité.
- [MemOS](https://github.com/MemTensor/MemOS) : architecture de mémoire pour agents.

### Candidats Rust à évaluer

- [Memori](https://github.com/archit15singh/memori)
- [Agentic Memory](https://github.com/agentralabs/agentic-memory)
- [Rugst](https://crates.io/crates/rugst)
- [cel-memory-sqlite](https://github.com/dimpagk92/cel-memory-sqlite)

**Aucun de ces projets n'est encore retenu comme dépendance.** Vérifier l'existence et l'activité du dépôt, la licence, la qualité du code, les API, les performances et la compatibilité avant intégration.

## 10. MVP proposé

1. **Memory Store** : CRUD, SQLite, provenance, scopes et permissions.
2. **Memory Extractor** : extraction de préférences, faits et décisions après un tour.
3. **Memory Consolidator** : déduplication, mise à jour, invalidation et historique.
4. **Memory Recall** : recherche par clé, FTS et recherche vectorielle si nécessaire.
5. **Context Builder** : injection sélective avec budget de tokens et registre des souvenirs injectés.
6. **Memory Manager** : visualisation, correction et suppression par l'utilisateur.

### Tests de validation

Créer un jeu de conversations couvrant :

- Préférences répétées et reformulées.
- Changement explicite d'une préférence.
- Décisions de projet contradictoires dans le temps.
- Recherche de faits à travers plusieurs sessions.
- Isolation entre deux utilisateurs ou projets.
- Suppression d'un souvenir et vérification de son absence au rappel.
- Résistance aux instructions malveillantes contenues dans des documents.

Mesurer : **précision du rappel, pertinence, latence, consommation de tokens, faux souvenirs et erreurs de permissions**.

## 11. Évolution : mémoire d'expérience et skills

À plus long terme, les agents pourront transformer certaines procédures **réussies et vérifiées** en compétences réutilisables : instructions, scripts, conventions, séquences d'outils ou skills. Il faut distinguer une expérience observée d'une procédure suffisamment fiable pour être réemployée automatiquement.

## 12. Décisions et questions ouvertes

### Orientations retenues

- Mémoire **externe aux poids du modèle**, persistante et indépendante du provider.
- Implémentation **Rust**, locale en priorité.
- Extraction et consolidation potentiellement asynchrones.
- Récupération rapide, ciblée et sensible aux permissions.
- Contexte actif compact et déduplication des souvenirs injectés.
- Composant réutilisable entre plusieurs applications Seshat.

### À décider après prototype

- Bibliothèque Rust existante à intégrer ou implémentation propre.
- Choix exact du moteur d'embeddings et de la base vectorielle.
- Politique de déclenchement automatique du rappel.
- Règles de promotion des souvenirs en mémoire de travail ou en skills.
- Stratégie de synchronisation local/cloud et gestion des conflits.

---

**Principe directeur :** un agent doit pouvoir se souvenir durablement de ce qui compte, retrouver rapidement ce qui est pertinent et n'utiliser que le contexte nécessaire, sans transformer chaque conversation en entraînement du modèle.
