// SPDX-License-Identifier: Apache-2.0
// A check and a bound key in one transaction on each transport, using generated code.
import com.oliviadb.client.NativeClient;
import com.oliviadb.client.OliviaDbClient;
import com.oliviadb.client.OliviaDbException.PreconditionFailedException;
import com.oliviadb.gen.posting.BankDb;
import com.oliviadb.gen.posting.Entry;
import com.oliviadb.gen.posting.Ledger;
import com.oliviadb.gen.posting.LedgerStatus;
import java.net.URI;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;

public class Posting {
    static void run(BankDb db, String id) {
        var account = Ledger.key(id);
        db.insert(Ledger.all(), Ledger.newNode(id).status(LedgerStatus.OPEN).nextSeq(0L).build());
        var done = db.txnValue(t -> {
            t.check(account, w -> w.status(LedgerStatus.OPEN));
            var seq = t.updateAs(account, p -> p.addNextSeq(1), Ledger.Added.NEXT_SEQ);
            t.insert(account.entries(), seq, new Entry.NewFields("posted"));
            return seq;
        });
        if (done.value().value() != 1L || !done.written().results().get(2).path().equals("Ledger/" + id + "/Entry/1")) {
            throw new AssertionError("the insert did not use the increment: " + done.written());
        }
        db.update(account, p -> p.setStatus(LedgerStatus.CLOSED));
        AtomicInteger runs = new AtomicInteger();
        try {
            db.txn(t -> {
                runs.incrementAndGet();
                t.check(account, w -> w.status(LedgerStatus.OPEN));
                t.update(account, p -> p.addNextSeq(1));
            });
            throw new AssertionError("the closed ledger accepted another posting");
        } catch (PreconditionFailedException e) {
            if (!e.field().orElseThrow().equals("status") || runs.get() != 1) {
                throw new AssertionError("check failure was not preserved", e);
            }
        }
        var entries = db.list(account.entries()).send().nodes().stream().map(Entry::memo).toList();
        if (!entries.equals(List.of("posted")) || db.get(account).send().nextSeq() != 1L) {
            throw new AssertionError("failed posting changed the ledger");
        }
    }

    public static void main(String[] args) {
        String key = System.getenv("OLIVIADB_KEY");
        String[] hp = System.getenv("OLIVIADB_NATIVE_ADDR").split(":");
        try (var http = OliviaDbClient.builder(URI.create(System.getenv("OLIVIADB_URL"))).apiKey(key).build();
                var nativeClient = NativeClient.connectTcp(hp[0], Integer.parseInt(hp[1]), "token", key)) {
            run(new BankDb(http), "http");
            run(new BankDb(nativeClient), "native");
        }
    }
}
