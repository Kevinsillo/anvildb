<?php

declare(strict_types=1);

namespace AnvilDb\Tests\Integration;

use AnvilDb\AnvilDb;
use AnvilDb\Collection\Collection;
use AnvilDb\Exception\AnvilDbException;
use PHPUnit\Framework\TestCase;

class AnvilDbTest extends TestCase
{
    private string $dataPath;
    private ?AnvilDb $db = null;

    protected function setUp(): void
    {
        $this->dataPath = sys_get_temp_dir() . '/anvildb_test_' . uniqid();
        mkdir($this->dataPath, 0777, true);
        $this->db = new AnvilDb($this->dataPath);
    }

    protected function tearDown(): void
    {
        if ($this->db !== null) {
            $this->db->close();
            $this->db = null;
        }

        $this->removeDirectory($this->dataPath);
    }

    private function removeDirectory(string $dir): void
    {
        if (!is_dir($dir)) {
            return;
        }

        $items = scandir($dir);
        foreach ($items as $item) {
            if ($item === '.' || $item === '..') {
                continue;
            }
            $path = $dir . '/' . $item;
            if (is_dir($path)) {
                $this->removeDirectory($path);
            } else {
                unlink($path);
            }
        }
        rmdir($dir);
    }

    // -------------------------------------------------------
    // Full CRUD flow
    // -------------------------------------------------------

    public function testCreateCollectionAndInsertDocument(): void
    {
        $this->db->createCollection('users');
        $collection = $this->db->collection('users');

        $doc = $collection->insert(['name' => 'Alice', 'age' => 30]);

        $this->assertArrayHasKey('id', $doc);
        $this->assertSame('Alice', $doc['name']);
        $this->assertSame(30, $doc['age']);
    }

    public function testFindById(): void
    {
        $this->db->createCollection('users');
        $collection = $this->db->collection('users');

        $inserted = $collection->insert(['name' => 'Bob', 'email' => 'bob@test.com']);
        $id = $inserted['id'];

        $found = $collection->find($id);

        $this->assertNotNull($found);
        $this->assertSame($id, $found['id']);
        $this->assertSame('Bob', $found['name']);
        $this->assertSame('bob@test.com', $found['email']);
    }

    public function testFindByIdReturnsNullForMissingDocument(): void
    {
        $this->db->createCollection('users');
        $collection = $this->db->collection('users');

        $result = $collection->find('nonexistent-id');

        $this->assertNull($result);
    }

    public function testUpdateDocument(): void
    {
        $this->db->createCollection('users');
        $collection = $this->db->collection('users');

        $inserted = $collection->insert(['name' => 'Charlie', 'age' => 25]);
        $id = $inserted['id'];

        $result = $collection->update($id, ['name' => 'Charlie Updated', 'age' => 26]);
        $this->assertTrue($result);

        $updated = $collection->find($id);
        $this->assertSame('Charlie Updated', $updated['name']);
        $this->assertSame(26, $updated['age']);
    }

    public function testDeleteDocument(): void
    {
        $this->db->createCollection('users');
        $collection = $this->db->collection('users');

        $inserted = $collection->insert(['name' => 'Dave']);
        $id = $inserted['id'];

        $result = $collection->delete($id);
        $this->assertTrue($result);

        $found = $collection->find($id);
        $this->assertNull($found);
    }

    // -------------------------------------------------------
    // Query builder
    // -------------------------------------------------------

    public function testWhereFilter(): void
    {
        $this->db->createCollection('products');
        $collection = $this->db->collection('products');

        $collection->insert(['name' => 'Apple', 'price' => 1.5]);
        $collection->insert(['name' => 'Banana', 'price' => 0.75]);
        $collection->insert(['name' => 'Cherry', 'price' => 3.0]);

        $results = $collection->where('price', '>', 1.0)->get();

        $this->assertCount(2, $results);
        $names = array_column($results, 'name');
        $this->assertContains('Apple', $names);
        $this->assertContains('Cherry', $names);
    }

    public function testWhereReachesNestedFieldsAndMatchesTextEnds(): void
    {
        $this->db->createCollection('places');
        $collection = $this->db->collection('places');
        $collection->insert(['name' => 'Alpha', 'address' => ['city' => 'Madrid']]);
        $collection->insert(['name' => 'Beta', 'address' => ['city' => 'Lima']]);
        $collection->insert(['name' => 'Alfa', 'address' => ['city' => 'Quito']]);

        $inLima = $collection->where('address.city', '=', 'Lima')->get();
        $this->assertSame(['Beta'], array_column($inLima, 'name'));

        $startsWithAl = $collection->where('name', 'starts_with', 'Al')->orderBy('name')->get();
        $this->assertSame(['Alfa', 'Alpha'], array_column($startsWithAl, 'name'));

        $endsWithA = $collection->where('name', 'ends_with', 'a')->get();
        $this->assertCount(3, $endsWithA);
    }

    public function testExistsTellsAMissingFieldFromANullOne(): void
    {
        $this->db->createCollection('contacts');
        $contacts = $this->db->collection('contacts');
        $contacts->insert(['name' => 'Ana', 'phone' => '600']);
        $contacts->insert(['name' => 'Beto', 'phone' => null]);
        $contacts->insert(['name' => 'Carla']);

        $has = $contacts->where('phone', 'exists', true)->orderBy('name')->get();
        $this->assertSame(['Ana', 'Beto'], array_column($has, 'name'));

        $lacks = $contacts->where('phone', 'exists', false)->get();
        $this->assertSame(['Carla'], array_column($lacks, 'name'));

        $noValue = $contacts->where('phone', '=', null)->orderBy('name')->get();
        $this->assertSame(['Beto', 'Carla'], array_column($noValue, 'name'));
    }

    public function testSelectDistinctFirstAndExists(): void
    {
        $this->db->createCollection('visits');
        $visits = $this->db->collection('visits');
        $visits->bulkInsert([
            ['page' => '/b', 'country' => 'ES', 'ms' => 30],
            ['page' => '/a', 'country' => 'PE', 'ms' => 10],
            ['page' => '/b', 'country' => 'ES', 'ms' => 20],
            ['page' => '/a', 'country' => 'ES', 'ms' => 40],
        ]);

        $pages = $visits->select(['page'])->distinct()->orderBy('page')->get();
        $this->assertSame([['page' => '/a'], ['page' => '/b']], $pages);

        $pairs = $visits->select(['page', ['field' => 'country', 'as' => 'c']])->distinct()->orderBy('page')->get();
        $this->assertSame(
            [['c' => 'PE', 'page' => '/a'], ['c' => 'ES', 'page' => '/a'], ['c' => 'ES', 'page' => '/b']],
            array_map(fn(array $row) => ['c' => $row['c'], 'page' => $row['page']], $pairs)
        );

        $second = $visits->select(['page'])->distinct()->orderBy('page')->offset(1)->limit(1)->get();
        $this->assertSame([['page' => '/b']], $second);

        $first = $visits->where('country', '=', 'PE')->first();
        $this->assertSame('/a', $first['page']);
        $this->assertNull($visits->where('country', '=', 'FR')->first());
        $this->assertTrue($visits->where('page', '=', '/b')->exists());
        $this->assertFalse($visits->where('page', '=', '/c')->exists());
        $this->assertSame(10, $visits->orderBy('ms')->first()['ms']);
    }

    public function testSqlSelectsAndWritesWithParameters(): void
    {
        $this->db->createCollection('people');
        $people = $this->db->collection('people');
        $people->insert(['id' => 'p1', 'name' => 'Ana', 'age' => 30]);
        $people->insert(['id' => 'p2', 'name' => 'Beto', 'age' => 25]);

        $rows = $this->db->sql('SELECT name FROM people WHERE age >= ? ORDER BY name', [26]);
        $this->assertSame([['name' => 'Ana']], $rows);

        $inserted = $this->db->sql('INSERT INTO people (id, name, age) VALUES (?, ?, ?)', ['p3', "O'Brien", 41]);
        $this->assertSame(['affected' => 1, 'ids' => ['p3']], $inserted);
        $this->assertSame([['name' => "O'Brien"]], $this->db->sql('SELECT name FROM people WHERE id = ?', ['p3']));

        $this->assertSame(['affected' => 2], $this->db->sql('UPDATE people SET age = 0 WHERE age > ? OR name = ?', [40, 'Beto']));
        $this->assertSame(['affected' => 1], $this->db->sql('DELETE FROM people WHERE id = ?', ['p3']));
        $this->assertSame([['n' => 2]], $this->db->sql('SELECT COUNT(*) AS n FROM people'));
    }

    public function testSqlSelectDistinct(): void
    {
        $this->db->createCollection('people');
        $this->db->collection('people')->bulkInsert([
            ['name' => 'Ana', 'role' => 'admin'],
            ['name' => 'Beto', 'role' => 'user'],
            ['name' => 'Carla', 'role' => 'user'],
        ]);

        $roles = $this->db->sql('SELECT DISTINCT role FROM people ORDER BY role');

        $this->assertSame([['role' => 'admin'], ['role' => 'user']], $roles);
    }

    public function testSqlRefusesWhatItDoesNotSupport(): void
    {
        $this->db->createCollection('people');

        try {
            $this->db->sql('SELECT UPPER(name) FROM people');
            $this->fail('Functions should be refused');
        } catch (\AnvilDb\Exception\AnvilDbException $e) {
            $this->assertStringContainsString('upper', $e->getMessage());
            $this->assertSame(1500, $e->getCode());
        }
    }

    public function testWhereEqualsFilter(): void
    {
        $this->db->createCollection('products');
        $collection = $this->db->collection('products');

        $collection->insert(['name' => 'Apple', 'category' => 'fruit']);
        $collection->insert(['name' => 'Carrot', 'category' => 'vegetable']);
        $collection->insert(['name' => 'Banana', 'category' => 'fruit']);

        $results = $collection->where('category', '=', 'fruit')->get();

        $this->assertCount(2, $results);
        $names = array_column($results, 'name');
        $this->assertContains('Apple', $names);
        $this->assertContains('Banana', $names);
    }

    public function testOrderBy(): void
    {
        $this->db->createCollection('items');
        $collection = $this->db->collection('items');

        $collection->insert(['name' => 'C', 'priority' => 3]);
        $collection->insert(['name' => 'A', 'priority' => 1]);
        $collection->insert(['name' => 'B', 'priority' => 2]);

        $results = $collection->orderBy('priority', 'asc')->get();

        $this->assertCount(3, $results);
        $this->assertSame('A', $results[0]['name']);
        $this->assertSame('B', $results[1]['name']);
        $this->assertSame('C', $results[2]['name']);
    }

    public function testOrderByDescending(): void
    {
        $this->db->createCollection('items');
        $collection = $this->db->collection('items');

        $collection->insert(['name' => 'C', 'priority' => 3]);
        $collection->insert(['name' => 'A', 'priority' => 1]);
        $collection->insert(['name' => 'B', 'priority' => 2]);

        $results = $collection->orderBy('priority', 'desc')->get();

        $this->assertCount(3, $results);
        $this->assertSame('C', $results[0]['name']);
        $this->assertSame('B', $results[1]['name']);
        $this->assertSame('A', $results[2]['name']);
    }

    public function testLimit(): void
    {
        $this->db->createCollection('items');
        $collection = $this->db->collection('items');

        $collection->insert(['name' => 'A', 'priority' => 1]);
        $collection->insert(['name' => 'B', 'priority' => 2]);
        $collection->insert(['name' => 'C', 'priority' => 3]);

        $results = $collection->orderBy('priority', 'asc')->limit(2)->get();

        $this->assertCount(2, $results);
        $this->assertSame('A', $results[0]['name']);
        $this->assertSame('B', $results[1]['name']);
    }

    public function testOffset(): void
    {
        $this->db->createCollection('items');
        $collection = $this->db->collection('items');

        $collection->insert(['name' => 'A', 'priority' => 1]);
        $collection->insert(['name' => 'B', 'priority' => 2]);
        $collection->insert(['name' => 'C', 'priority' => 3]);

        $results = $collection->orderBy('priority', 'asc')->offset(1)->limit(2)->get();

        $this->assertCount(2, $results);
        $this->assertSame('B', $results[0]['name']);
        $this->assertSame('C', $results[1]['name']);
    }

    public function testWhereWithOrderByAndLimit(): void
    {
        $this->db->createCollection('products');
        $collection = $this->db->collection('products');

        $collection->insert(['name' => 'A', 'price' => 10]);
        $collection->insert(['name' => 'B', 'price' => 20]);
        $collection->insert(['name' => 'C', 'price' => 30]);
        $collection->insert(['name' => 'D', 'price' => 40]);

        $results = $collection
            ->where('price', '>=', 20)
            ->orderBy('price', 'desc')
            ->limit(2)
            ->get();

        $this->assertCount(2, $results);
        $this->assertSame('D', $results[0]['name']);
        $this->assertSame('C', $results[1]['name']);
    }

    // -------------------------------------------------------
    // Bulk insert
    // -------------------------------------------------------

    public function testBulkInsert(): void
    {
        $this->db->createCollection('logs');
        $collection = $this->db->collection('logs');

        $docs = [
            ['message' => 'Log 1', 'level' => 'info'],
            ['message' => 'Log 2', 'level' => 'warn'],
            ['message' => 'Log 3', 'level' => 'error'],
        ];

        $results = $collection->bulkInsert($docs);

        $this->assertCount(3, $results);
        foreach ($results as $doc) {
            $this->assertArrayHasKey('id', $doc);
        }

        $all = $collection->all();
        $this->assertCount(3, $all);
    }

    // -------------------------------------------------------
    // List collections
    // -------------------------------------------------------

    public function testListCollections(): void
    {
        $this->db->createCollection('alpha');
        $this->db->createCollection('beta');
        $this->db->createCollection('gamma');

        $collections = $this->db->listCollections();

        $this->assertContains('alpha', $collections);
        $this->assertContains('beta', $collections);
        $this->assertContains('gamma', $collections);
    }

    public function testDropCollection(): void
    {
        $this->db->createCollection('temp');
        $collections = $this->db->listCollections();
        $this->assertContains('temp', $collections);

        $this->db->dropCollection('temp');
        $collections = $this->db->listCollections();
        $this->assertNotContains('temp', $collections);
    }

    // -------------------------------------------------------
    // Count
    // -------------------------------------------------------

    public function testCount(): void
    {
        $this->db->createCollection('items');
        $collection = $this->db->collection('items');

        $this->assertSame(0, $collection->count());

        $collection->insert(['name' => 'A']);
        $collection->insert(['name' => 'B']);
        $collection->insert(['name' => 'C']);

        $this->assertSame(3, $collection->count());
    }

    public function testCountAfterDelete(): void
    {
        $this->db->createCollection('items');
        $collection = $this->db->collection('items');

        $doc = $collection->insert(['name' => 'A']);
        $collection->insert(['name' => 'B']);

        $this->assertSame(2, $collection->count());

        $collection->delete($doc['id']);

        $this->assertSame(1, $collection->count());
    }

    // -------------------------------------------------------
    // Indexes
    // -------------------------------------------------------

    public function testCreateAndDropIndex(): void
    {
        $this->db->createCollection('indexed');
        $collection = $this->db->collection('indexed');

        // Should not throw
        $collection->createIndex('email', 'hash');

        // Insert and query should still work with index
        $collection->insert(['email' => 'test@example.com', 'name' => 'Test']);
        $results = $collection->where('email', '=', 'test@example.com')->get();
        $this->assertCount(1, $results);
        $this->assertSame('Test', $results[0]['name']);

        // Drop index should not throw
        $collection->dropIndex('email');
    }

    // -------------------------------------------------------
    // Schema validation
    // -------------------------------------------------------

    public function testSchemaValidationAcceptsValidDocument(): void
    {
        $this->db->createCollection('strict');
        $collection = $this->db->collection('strict');

        $schema = [
            'name' => 'string',
            'age' => 'int',
        ];

        $collection->setSchema($schema);

        $doc = $collection->insert(['name' => 'Valid User', 'age' => 25]);
        $this->assertArrayHasKey('id', $doc);
        $this->assertSame('Valid User', $doc['name']);
    }

    public function testSchemaValidationRejectsInvalidDocument(): void
    {
        $this->db->createCollection('strict');
        $collection = $this->db->collection('strict');

        $schema = [
            'name' => 'string',
            'age' => 'int',
        ];

        $collection->setSchema($schema);

        $this->expectException(AnvilDbException::class);

        // Providing wrong type for 'age' should fail validation
        $collection->insert(['name' => 'Invalid User', 'age' => 'not_a_number']);
    }

    // -------------------------------------------------------
    // All documents
    // -------------------------------------------------------

    public function testAllReturnsAllDocuments(): void
    {
        $this->db->createCollection('data');
        $collection = $this->db->collection('data');

        $collection->insert(['key' => 'val1']);
        $collection->insert(['key' => 'val2']);

        $all = $collection->all();
        $this->assertCount(2, $all);
    }

    // -------------------------------------------------------
    // Edge cases
    // -------------------------------------------------------

    public function testClosePreventsFurtherOperations(): void
    {
        $db = new AnvilDb($this->dataPath);
        $db->createCollection('test_close');
        $db->close();

        $this->expectException(AnvilDbException::class);
        $db->createCollection('should_fail');
    }

    public function testPatchAndUpsert(): void
    {
        $db = new \AnvilDb\AnvilDb($this->freshDir());
        $db->createCollection('c');
        $c = $db->collection('c');
        $id = $c->insert(['a' => 'keep', 'b' => null])['id'];

        $patched = $c->patch($id, ['a' => 'new', 'b' => 2], onlyEmpty: true);
        $this->assertSame('keep', $patched['a']);
        $this->assertSame(2, $patched['b']);
        $this->assertSame($patched, $c->patch($id, []));

        $first = $c->upsert(['uid' => 7], ['state' => 'new']);
        $second = $c->upsert(['uid' => 7], ['state' => 'read']);
        $this->assertSame($first['id'], $second['id']);
        $this->assertSame('read', $second['state']);
        $this->assertSame(2, $c->count());
    }

    public function testCompositeUniqueIndex(): void
    {
        $db = new \AnvilDb\AnvilDb($this->freshDir());
        $db->createCollection('c');
        $c = $db->collection('c');
        $c->createIndex(['agency', 'ref'], 'unique');
        $c->insert(['agency' => 'a', 'ref' => 'X']);
        $c->insert(['agency' => 'b', 'ref' => 'X']);

        $this->expectExceptionCode(\AnvilDb\Exception\AnvilDbException::DUPLICATE_KEY);
        $c->insert(['agency' => 'a', 'ref' => 'X']);
    }

    public function testListDocumentIsRejectedWithoutCrashing(): void
    {
        $db = new \AnvilDb\AnvilDb($this->freshDir());
        $db->createCollection('c');
        $c = $db->collection('c');

        try {
            $c->insert(['a', 'b']);
            $this->fail('A list is not a document');
        } catch (\AnvilDb\Exception\AnvilDbException $e) {
            $this->assertSame(\AnvilDb\Exception\AnvilDbException::VALIDATION, $e->getCode());
        }

        $this->assertArrayHasKey('id', $c->insert([]));
    }

    public function testFindDistinguishesMissingDocumentFromMissingCollection(): void
    {
        $db = new \AnvilDb\AnvilDb($this->freshDir());
        $db->createCollection('c');
        $this->assertNull($db->collection('c')->find('nope'));

        $this->expectExceptionCode(\AnvilDb\Exception\AnvilDbException::COLLECTION_NOT_FOUND);
        $db->collection('nope')->find('x');
    }

    public function testOpenFailureExplainsWhy(): void
    {
        $this->expectExceptionMessage('64-character hex string');
        new \AnvilDb\AnvilDb($this->freshDir(), 'not-a-key');
    }

    public function testDriverNameMatchesSelection(): void
    {
        $db = new \AnvilDb\AnvilDb($this->freshDir());

        $this->assertSame(getenv('ANVILDB_DRIVER') ?: 'ffi', $db->getDriverName());
    }

    public function testProcessDriverExplainsAServerBinaryWithoutPermission(): void
    {
        if (PHP_OS_FAMILY === 'Windows') {
            $this->markTestSkipped('Execute permission works differently on Windows');
        }

        $binary = tempnam(sys_get_temp_dir(), 'anvildb_bin_');
        chmod($binary, 0644);
        $previous = getenv('ANVILDB_BIN_PATH');
        putenv("ANVILDB_BIN_PATH={$binary}");

        try {
            $this->expectException(\AnvilDb\Exception\ProcessException::class);
            $this->expectExceptionMessage('chmod +x');
            (new \AnvilDb\Driver\ProcessDriver())->open($this->freshDir(), null);
        } finally {
            putenv($previous === false ? 'ANVILDB_BIN_PATH' : "ANVILDB_BIN_PATH={$previous}");
            unlink($binary);
        }
    }

    public function testCsvKeepsTextThatLooksNumeric(): void
    {
        $dir = $this->freshDir();
        mkdir($dir);
        $csv = "{$dir}/in.csv";
        file_put_contents($csv, "\xEF\xBB\xBFcode,phone,age,ratio,ok,big,note\n"
            . "007,+34600000000,41,1.5,false,12345678901234567890,\"\"\"quoted\"\"\"\n\n");

        $this->db->createCollection('csv');
        $collection = $this->db->collection('csv');
        $this->assertSame(1, $collection->importCsv($csv));

        $doc = $collection->all()[0];
        unset($doc['id']);
        ksort($doc);
        $expected = [
            'code' => '007',
            'phone' => '+34600000000',
            'age' => 41,
            'ratio' => 1.5,
            'ok' => false,
            'big' => '12345678901234567890',
            'note' => '"quoted"',
        ];
        ksort($expected);
        $this->assertSame($expected, $doc);
    }

    public function testCsvExportIncludesEveryFieldAndSurvivesImport(): void
    {
        $dir = $this->freshDir();
        mkdir($dir);
        $csv = "{$dir}/out.csv";
        $this->db->createCollection('source');
        $this->db->createCollection('copy');
        $documents = [
            ['id' => '1', 'active' => false],
            ['id' => '2', 'active' => true, 'tags' => ['a'], 'path' => 'C:\\"x"'],
        ];
        $this->db->collection('source')->bulkInsert($documents);

        $this->db->collection('source')->exportCsv($csv);
        $this->db->collection('copy')->importCsv($csv);

        $copy = $this->db->collection('copy');
        $this->assertSame(false, $copy->find('1')['active'] ?? null);
        $this->assertSame(['a'], $copy->find('2')['tags']);
        $this->assertSame($documents[1]['path'], $copy->find('2')['path']);
    }

    public function testWhereInAcceptsArraysWithGaps(): void
    {
        $this->db->createCollection('gaps');
        $collection = $this->db->collection('gaps');
        $collection->insert(['n' => 2]);

        $this->assertCount(1, $collection->whereIn('n', array_filter([0, 2]))->get());
    }

    public function testMisspelledOperatorIsAnError(): void
    {
        $this->db->createCollection('ops');

        $this->expectException(AnvilDbException::class);
        $this->db->collection('ops')->where('n', '=>', 1)->get();
    }

    public function testCreateCollectionIfNotExists(): void
    {
        $this->db->configureDurability();
        $this->db->createCollection('twice', ifNotExists: true);
        $this->db->collection('twice')->insert(['n' => 1]);
        $this->db->createCollection('twice', ifNotExists: true);

        $this->assertSame(1, $this->db->collection('twice')->count());
    }

    public function testCollectionKeepsTheDatabaseOpen(): void
    {
        $dir = $this->freshDir();
        $open = static function () use ($dir): Collection {
            $db = new AnvilDb($dir);
            $db->createCollection('kept');
            $db->configureBuffer(100, 60);

            return $db->collection('kept');
        };

        $collection = $open();
        $collection->insert(['n' => 1]);
        $this->assertSame(1, $collection->count());

        // Dropping the last reference closes the database, writing what was buffered
        unset($collection);
        $this->assertSame(1, (new AnvilDb($dir))->collection('kept')->count());
    }

    public function testExplicitCloseStopsItsCollections(): void
    {
        $this->db->createCollection('closed');
        $collection = $this->db->collection('closed');
        $this->db->close();

        $this->expectException(AnvilDbException::class);
        $collection->count();
    }

    private function freshDir(): string
    {
        $dir = sys_get_temp_dir() . '/anvildb_it_' . bin2hex(random_bytes(6));
        $this->extraDirs[] = $dir;

        return $dir;
    }

    /** @var list<string> */
    private array $extraDirs = [];

    /** @after */
    protected function removeExtraDirs(): void
    {
        foreach ($this->extraDirs as $dir) {
            if (!is_dir($dir)) {
                continue;
            }
            $files = new \RecursiveIteratorIterator(
                new \RecursiveDirectoryIterator($dir, \FilesystemIterator::SKIP_DOTS),
                \RecursiveIteratorIterator::CHILD_FIRST,
            );
            foreach ($files as $file) {
                $file->isDir() ? rmdir($file->getPathname()) : unlink($file->getPathname());
            }
            rmdir($dir);
        }
        $this->extraDirs = [];
    }
}
