int volatile sink;

namespace outer {
struct Row {
    int values[4];
    double weight;
};

struct Table {
    Row rows[8];
    int sum(const Row &row) const;
    template <typename F> int each(F f) const
    {
        int total = 0;
        for (const Row &row : rows)
            total += f(row, sum(row));
        return total;
    }
};

__declspec(noinline) int Table::sum(const Row &row) const
{
    int total = 0;
    for (int value : row.values)
        total += value;
    return total;
}
}

namespace {
inline int scaled(const outer::Row &row, int value)
{
    int weight = int(row.weight);
#line 1 "scaled.inc"
    sink = weight;
    return weight * value;
}
}
#line 42 "fixture-pdb.cpp"

__declspec(noinline) int withArguments(const outer::Table *const tables, int (*each)(int), const outer::Row (&rows)[8])
{
    int total = tables->each([](const outer::Row &row, int value) { return scaled(row, value) + 1; });
    try {
        total += each(total);
    } catch (...) {
        sink = 1;
    }
    return total + scaled(rows[1], total);
}

static int doubled(int value)
{
    return value * 2;
}

extern "C" int __CxxFrameHandler3(...)
{
    return 0;
}

extern "C" int _fltused = 0;

extern "C" int entry()
{
    static outer::Table table;
    sink = withArguments(&table, doubled, table.rows);
    return table.sum(table.rows[sink & 7]);
}
