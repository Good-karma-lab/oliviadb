<!-- SPDX-License-Identifier: Apache-2.0 -->
# Framework adapters

Use [MCP](mcp.md) when your agent can call OliviaDB tools directly. Use an adapter when
the framework expects its own session, history, checkpoint or vector-store interface.
Keep application records on the [native protocol](protocols.md); the adapters here
use the SDKs' HTTP clients for agent state and memory.

## Start

[Run OliviaDB](run.md), then give the adapter a `read` and `memory` API key and configure
its SDK client with the server URL and trusted CA. Use the same namespace and
session identifier when resuming a session; use a different namespace for a different
application. For example, an OpenAI Agents SDK session can persist its input without
calling a language model:

```sh
python -m pip install oliviadb-openai-agents
```

```python
import asyncio
import os

from oliviadb import OliviaDbClient
from oliviadb_openai_agents import OliviaDBSession

client = OliviaDbClient(
    os.environ["OLIVIADB_URL"],
    api_key=os.environ["OLIVIADB_KEY"],
    ca_file=os.environ["OLIVIADB_CA_FILE"],
)

async def main():
    session = OliviaDBSession("support-demo", client)
    await session.add_items([{"role": "user", "content": "Give me an email receipt."}])
    resumed = OliviaDBSession("support-demo", client)
    assert (await resumed.get_items())[-1]["content"] == "Give me an email receipt."

asyncio.run(main())
```

Pass that session to `Runner.run(..., session=session)` when running the agent. The
adapter repositories linked below have runnable integration tests against OliviaDB.

```text
Framework session or store -> OliviaDB adapter -> SDK -> agent state and/or memory
```

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-develop skill, identify our framework's persistence interface,
    wire it to OliviaDB under a dedicated namespace and test that a fresh process
    can resume a session without access to another principal's data.
    ```

## Choose an adapter

For Python, `python -m pip install` the package in the table. For Node.js, use
`npm install` with the adapter, `@olivia-db/client` and the peer dependencies listed
in its README. For Java, add a Maven dependency in group `com.olivia-db` and select
a version matching your OliviaDB client. The setup column assumes that `client` is
your configured OliviaDB SDK client.

| Framework | Adapter package | Minimal wiring | What it stores or calls |
|---|---|---|---|
| OpenAI Agents SDK | `oliviadb-openai-agents` | `OliviaDBSession("support", client)` as the runner's session | Ordered conversation items in state |
| Google ADK | `oliviadb-google-adk` | Give `Runner` an `OliviaDBSessionService(client)` and, optionally, `OliviaDBMemoryService(client)` | Session events, session/user/app state and ranked state search |
| LangGraph | `oliviadb-langgraph` | `graph.compile(checkpointer=OliviaDBSaver(client), store=OliviaDBStore(client))` | Checkpoints, pending writes and a state store with TTL, filters and search |
| CrewAI | `oliviadb-crewai` | `Memory(storage=OliviaDBStorage(client), embedder=embed)` | Scoped state documents and search with CrewAI embeddings |
| LlamaIndex | `oliviadb-llamaindex` | Give `Memory.from_defaults` an `OliviaDBChatStore(client)` and optionally an `OliviaDBMemoryBlock(client=client, thread="support")` | Chat history in state; block flush and retrieval use remember and recall |
| Microsoft Agent Framework | `oliviadb-agent-framework` | Give `Agent` an `OliviaDBHistoryProvider(client)` and/or `OliviaDBMemoryProvider(client, thread="support")` in `context_providers` | State for history; remember and recall around a run |
| Vercel AI SDK | `@olivia-db/ai-sdk` | `oliviaDbMemoryTools({ client, thread: "support" })` as generation tools | Remember, recall and optional middleware; chat persistence in state |
| Mastra | `@olivia-db/mastra` | Add `new OliviaDBMemoryStorage(client, ["mastra", "support"])` as the memory domain of a `MastraCompositeStore` | Threads, messages, resources and working memory in state |
| LangChain4j | `oliviadb-langchain4j` | `new OliviaDbChatMemoryStore(client)` as the chat store; `OliviaDbEmbeddingStore` for vectors | Messages and embedding records in state |
| Spring AI | `oliviadb-spring-ai` | `new OliviaDbChatMemoryRepository(client)` as the repository; `OliviaDbVectorStore` for vectors | Messages and vector documents in state |

See the [Python adapters](https://github.com/OliviaDB/oliviadb-python/tree/main/adapters),
[Node.js adapters](https://github.com/OliviaDB/oliviadb-js/tree/main/adapters) and
[Java adapters](https://github.com/OliviaDB/oliviadb-java/tree/main/adapters) for
supported framework versions and integration tests. For Spring repositories over
business records, see the separate [Spring Boot integration](spring.md).

## Switches and limits

* Enable or remove the adapter in the framework's own configuration. No new server
  listener is needed. Changing adapters does not migrate old state; keep the same
  application namespace to reconnect the same adapter, not to interchange different
  frameworks' document formats.
* A state document is at most 1 MiB (HTTP 413 `body-too-large`, see [limits](limits.md)). What
  the adapters do about it:

  | Adapter | Large values |
  | --- | --- |
  | LangGraph (`OliviaDBSaver`) | A channel value, a pending write, a checkpoint or its metadata over 256 K characters of base64 is split into pieces in the `parts` namespace of the thread; the document that names them is written last. |
  | Vercel AI SDK (`saveChat`) | A chat over 256 K characters of JSON is split by messages into pieces next to the chat document, replaced as a whole. One message over 1 MiB is refused with the server's 413. |
  | LangChain4j (`OliviaDbChatMemoryStore`) | The whole chat is one document, written by every `updateMessages` call: a chat whose messages together pass 1 MiB (about 1,200 messages of 1,000 characters) is refused with 413 and is not split. |
  | Other adapters | One document per value, message or item (the Spring AI repository, one per message): a single item over 1 MiB is refused with 413 (the Python client raises `OliviaDbError` with status 413, not `OutcomeUnknownError`, also for a body of several MiB). |

* The AI SDK middleware (`withOliviaDbMemory`) remembers each exchange of `generateText` and of
  `streamText`; a stream that ends with an error part, or that the caller cancels, is not remembered.
* Server [limits](limits.md) apply. A search over framework-supplied embeddings
  needs a consistent embedding model and vector dimension. It is not the memory
  recall and reranking pipeline.
* **`saveAll` of the Spring AI chat memory replaces a conversation as one step.** The messages
  go to a new generation (a namespace under the conversation) and one write of a pointer
  document makes it current, so parallel `saveAll` calls leave one complete list (the last
  pointer wins) and a reader sees the old list or the new one, never a mixture. The previous
  generation is removed afterwards; a conversation written by an earlier version is read as it
  is and replaced by its first `saveAll`. If a `saveAll` fails before the pointer is written, its
  generation stays as unreferenced state until `deleteByConversationId`.
* These interfaces do not grant aggregate access, fact assertion and retraction,
  watches or subject erasure. Use the [MCP tools](mcp.md) or an appropriate SDK for
  those, with their own rights. Do not treat deleting a framework chat as subject
  erasure.
