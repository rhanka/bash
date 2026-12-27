//! Native fuel-invariance and limit tests for JQB PR 1 builtins (zero R4 panic sites).
use super::super::super::{parse, Caps, Eval, JsonMode, Meter, Next, QueryFail, Reader, Style, Values, Writer};
use crate::fiber::Fail;
use crate::limits::Resolved;
use crate::mem::{Budget, KChunks, LimitId};

type T = Result<(), String>;

fn render_all(filter: &[u8], json: &[u8], yields_every: usize, set: &[(&str, u64)]) -> Result<Vec<u8>, QueryFail> {
    crate::mem::testing::reset(1 << 30);
    let budget = Budget::root(LimitId(40), 1 << 40).map_err(|e| QueryFail::Fail(Fail::Mem(e)))?;
    let mut lim = Resolved::of_profile(0);
    for &(k, v) in set { lim.set(k, v); }
    let mut values = Values::new_in(&budget);
    let mut meter = Meter::new(Caps::of_limits(&lim), &budget);
    let mut reader = Reader::new(json, JsonMode::Single, &budget)?;
    let input = match reader.next(&mut values, &mut meter)? { Next::Item(v) => v, Next::End => super::super::super::Value::Null };
    let prog = parse(filter, &mut values, &mut meter)?;
    let mut eval = Eval::new(&budget);
    eval.begin(prog.root, input);
    let mut ticks = 0usize;
    let results = loop {
        if let Some(r) = eval.poll(&prog, &mut values, &mut meter, &mut || {
            ticks += 1;
            yields_every > 0 && ticks % (yields_every * 2) == 1
        })? { break r; }
    };
    let mut out = KChunks::new_in(&budget);
    let mut writer = Writer::new(Style { compact: true, ..Style::default() }, &budget);
    for &v in results.as_slice() {
        while let Next::Item(()) = writer.poll(v, &values, &mut meter, &mut out)? {}
    }
    let mut bytes = Vec::new();
    for c in out.chunks() { bytes.extend_from_slice(c); }
    Ok(bytes)
}

#[test]
fn fuel_invariance_and_limits() -> T {
    let cases: &[(&[u8], &[u8], &[u8])] = &[
        (b"[has(\"a\",\"b\"), has(empty)]", b"{\"a\":1,\"b\":2}", b"[true,false]\n"),
        (b"[flatten(null), flatten(true), flatten(\"2\"), flatten([2])]", b"[[1,[2]]]", b"[[[1,[2]]],[1,[2]],[1,2],[1,2]]\n"),
        (b"[.[] | type] | reverse | join(\",\") | split(\",\")", b"[null,1,\"a\"]", b"[\"string\",\"number\",\"null\"]\n"),
        (b"to_entries | from_entries | keys", b"{\"b\":1,\"a\":2}", b"[\"a\",\"b\"]\n"),
        (b"[add,add(1,2),add(empty),add(true),([{\"k\":null,\"v\":1}]|from_entries)]", b"[1,2,3]", b"[6,3,null,null,{\"null\":1}]\n"),
        (b"reverse", b"\"a\xf0\x9f\x98\x80b\"", b"\"b\\ude00\\ud83da\"\n"),
        (b"sort_by(.k) | unique_by(.k) | length", b"[{\"k\":2},{\"k\":1},{\"k\":2}]", b"2\n"),
        (b"group_by(.k) | map(length)", b"[{\"k\":2},{\"k\":1},{\"k\":2}]", b"[2,1]\n"),
        (b"[range(0; 10; 3)] | join(\",\") | split(\",\")", b"null", b"[\"0\",\"3\",\"6\",\"9\"]\n"),
        (b"[contains([[3,4]]), contains([[3,6]]), contains([1],[3])]", b"[[1,2],[3,4,5]]", b"[true,false,false]\n"),
        (b"[limit(2; range(10))] | last", b"null", b"1\n"),
        (b"[nth(1,2; 10,20,30), limit(1,2; 10,20,30)]", b"null", b"[20,30,10,10,20]\n"),
        (b"map(.+1) | reverse | add", b"[1,2,3]", b"9\n"),
        (b"map_values(.+1) | with_entries(.value *= 2)", b"{\"a\":1,\"b\":2}", b"{\"a\":4,\"b\":6}\n"),
        (b"[recurse(.a?; . != null)] | length", b"{\"a\":{\"a\":1}}", b"3\n"),
        (b"[paths(numbers)]", b"{\"a\":[1,{\"b\":2,\"c\":\"x\"}]}", b"[[\"a\",0],[\"a\",1,\"b\"]]\n"),
        (b"[leaf_paths]", b"{\"a\":[],\"b\":[1,{\"c\":2}]}", b"[[\"b\",0],[\"b\",1,\"c\"]]\n"),
        (b"any(. > 2) and all(. < 10)", b"[1,2,3]", b"true\n"),
        (b"nth(2; range(10))", b"null", b"2\n"),
        (b"@base64 | @base64d", b"\"h\xc3\xa9llo\"", b"\"h\xc3\xa9llo\"\n"),
        (b"@uri", b"\"a b/c\"", b"\"a%20b%2Fc\"\n"),
        (b"@csv", b"[1,\"a,b\",null]", b"\"1,\\\"a,b\\\",\"\n"),
        (b"@tsv", b"[\"a\\tb\",null]", b"\"a\\\\tb\\t\"\n"),
        (b"@sh", b"\"a'b\"", b"\"'a'\\\\''b'\"\n"),
        (b"@html", b"\"<b>\"", b"\"&lt;b&gt;\"\n"),
        (b"explode | implode", b"\"a\xc3\xa9\xf0\x9f\x98\x80\"", b"\"a\xc3\xa9\xf0\x9f\x98\x80\"\n"),
        (b"[index(\"b\"), rindex(\"b\"), indices(\"aa\")]", b"\"aaaa\"", b"[null,null,[0,1,2]]\n"),
        (b"[test(\"ab\";\"i\"), (match(\"A(B)\").string), (capture(\"(?<k>[a-z]+)\").k)]", b"\"xAB\"", b"[true,\"AB\",\"x\"]\n"),
        (b"[(\"a1b2\"|scan(\"[0-9]+\")),(\"a,b\"|splits(\",\"))]", b"null", b"[\"1\",\"2\",\"a\",\"b\"]\n"),
        (b"gsub(\"([a-z]+)\"; \"[$1]\")", b"\"hi there\"", b"\"[hi] [there]\"\n"),
        (b"sub(\"a\"; \"X\")", b"\"aba\"", b"\"Xba\"\n"),
        (b"[(\"abcdefghij\"|gsub(\"(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\";\"$10,$100,$99\")),(\"abcdefghijkl\"|gsub(\"(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)(l)\";\"$12\")),(\"abc\"|gsub(\"(a)(b)(c)\";\"$23\")),(\"ab\"|gsub(\"(a)(b)\";\"$01,$00,$3\")),(\"a\"|gsub(\"(a)\";\"x$2y,$99\"),gsub(\"a\";\"$1\"),gsub(\"(a)(b)?\";\"[$2]\"))]", b"null", b"[\"j,j0,i9\",\"l\",\"b3\",\"a,ab,ab3\",\"xa2y,a99\",\"a1\",\"[]\"]\n"),
        (b"[\"\\\\1\",\"\\\\\\\\1\",\"\\\\$1\",\"\\\\\\\\$1\",\"\\\\n\",\"x\\\\\",\"x\\\\\\\\\"]|map(. as $r|\"a\"|gsub(\"(a)\";$r))", b"null", b"[\"1\",\"\\\\1\",\"$1\",\"\\\\a\",\"n\",\"x\\\\\",\"x\\\\\"]\n"),
        (b"[null,true,[1],{\"a\":1},\"a\"]|map(try([.]|implode)catch.)", b"null", b"[\"number (null) can't be imploded, unicode codepoint needs to be numeric\",\"number (null) can't be imploded, unicode codepoint needs to be numeric\",\"number (null) can't be imploded, unicode codepoint needs to be numeric\",\"number (null) can't be imploded, unicode codepoint needs to be numeric\",\"string (\\\"a\\\") can't be imploded, unicode codepoint needs to be numeric\"]\n"),
        (b"[test(\"a**\"),test(\"a*+\"),test(\"a+*\"),test(\"a?+\"),test(\"a{1,2}*\"),test(\"a{2}*\"),test(\"a*+*\"),test(\"(a*)*\"),match(\"a**\"),gsub(\"a**\";\"X\"),(match(\"a*?\").length)]", b"\"abc\"", b"[false,false,false,false,false,false,false,true,null,\"abc\",0]\n"),
        (b"[test(\"\\\\p{L}\"),test(\"\\\\P{L}\"),test(\"[\\\\p{L}]\"),match(\"\\\\p{L}\"),gsub(\"\\\\p{L}\";\"X\")]", b"\"p\"", b"[false,false,false,null,\"p\"]\n"),
        (b"[test(\"^*\"),test(\"$^*\"),test(\"^*b\"),test(\"a^*\"),test(\"$*\"),test(\"^+\"),test(\"$+\"),test(\"\\\\b*\"),test(\"a^+\"),test(\"(^**)\"),[scan(\"^*\")],gsub(\"^*\";\"X\")]", b"\"abc\"", b"[true,true,true,true,true,true,true,true,false,false,[\"\",\"\",\"\",\"\"],\"XaXbXcX\"]\n"),
        (b"[capture(\"(?<x>b)\";\"g\"),capture(\"(?<x>b)\";\"i\")]", b"\"abc\"", b"[{\"x\":\"b\"},{\"x\":\"b\"}]\n"),
        (b"[test(\"(?<1a>x)\"),match(\"(?<1a>x)\"),capture(\"(?<1a>x)\"),[splits(\"(?<1a>x)\")],match(\"(?<a b>x)\")]", b"\"abc\"", b"[false,null,null,[],null]\n"),
        (b"[(\"abc\"|[splits(\"^\")]),(\"abc\"|[splits(\"\\\\A\")]),(\"a\\nb\"|[splits(\"^\";\"m\")]),(\"\"|[splits(\"^\")]),(\"ab\"|[splits(\"\\\\B\")]),(\"a\\n\"|[splits(\"^\";\"m\")])]", b"null", b"[[\"\",\"abc\"],[\"\",\"abc\"],[\"\",\"a\\n\",\"b\"],[],[\"a\",\"b\"],[]]\n"),
        (b"[(\"a\"|gsub(\"(?<x>a)\";\"${x}\")),(\"ab\"|gsub(\"(?<x>a)(?<y>b)\";\"${y}${x}\")),(\"aba\"|sub(\"(?<x>a)\";\"${x}\")),(\"a\"|gsub(\"(?<x>a)(?<y>b)?\";\"${x}:${y}\")),(\"a\"|gsub(\"(?<x>a)\";\"${y}\")),(\"a\"|gsub(\"(?<x>a)\";\"${x\")),(\"a\"|gsub(\"(?<x>a)\";\"${}\"))]", b"null", b"[\"a\",\"ba\",\"aba\",\"a:\",\"${y}\",\"${x\",\"${}\"]\n"),
        (b"[(\"aa\"|[scan(\"(a*)*\")]),(\"aa\"|[scan(\"(a*)+\")]),(\"b\"|[scan(\"(a*)*\")]),(\"aa\"|[scan(\"(a|aa)*\")]),(\"aa\"|[scan(\"((a)*)*\")]),(\"b\"|capture(\"(?<x>a*)*\"))]", b"null", b"[[[\"aa\"],[\"\"]],[[\"aa\"],[\"\"]],[[\"\"],[\"\"]],[[\"a\"],[null]],[[\"aa\",\"a\"],[\"\",null]],{\"x\":\"\"}]\n"),
        (b"[(\"\"|index(\"\")),(\"\"|rindex(\"\")),(\"a\"|index(\"\"))]", b"null", b"[null,0,0]\n"),
        (b"[(\"true\"|toboolean),(\"  a  \"|trim),(\"  a  \"|ltrim),(\"  a  \"|rtrim),([1,2,4]|bsearch(2),bsearch(3))]", b"null", b"[true,\"a\",\"a  \",\"  a\",1,-3]\n"),
        (b"[([[1,2],[3]]|combinations),([0,1]|combinations(2)),([[1,2],[3,4]]|transpose)]", b"null", b"[[1,3],[2,3],[0,0],[0,1],[1,0],[1,1],[[1,3],[2,4]]]\n"),
        (b"[(2|IN(1,2,3)),IN(1,2;2,3),INDEX(range(2);.+10),isempty(empty),isvalid(.a.b),skip(1;1,2,3)]", b"{\"a\":1}", b"[true,true,{\"10\":0,\"11\":1},true,false,2,3]\n"),
        (b"[(1|until(.>=8;.*2)),(1|while(.<8;.*2)),(0|repeat(if .<2 then .+1 else empty end)),([1,null]|recurse_down)]", b"null", b"[8,1,2,4,0,1,2,[1,null],1,null]\n"),
        (b"[([[3,1],[2]]|walk(if type==\"array\" then sort else . end)),pick(.a,.b.c)]", b"{\"a\":1,\"b\":{\"c\":2,\"d\":3}}", b"[[[1,3],[2]],{\"a\":1,\"b\":{\"c\":2}}]\n"),
        (b"[try pick(.[0],.a) catch .,try pick(.a,.[0]) catch .,try pick(.a.b,.a[0]) catch .,try pick(.a[0],.a.b) catch .]", b"{\"a\":1}", b"[\"Cannot index array with string\",\"Cannot index object with number\",\"Cannot index object with number\",\"Cannot index array with string\"]\n"),
        (b"[pick(.[1.5]),pick(.[2.7]),pick(.[0.1]),pick(.[1.0])]", b"[10,20,30]", b"[[10,20,30],[10,20,30],[10,20,30],[null,20]]\n"),
        (b"pick(.a[1.5])", b"{\"a\":[10,20]}", b"{\"a\":[10,20]}\n"),
        (b"[[combinations(2,3)],[combinations(0,2)],(try combinations(empty) catch .),(1|combinations(empty))]", b"[1,2]", b"[[[1,1],[1,2],[2,1],[2,2]],[[]],\"combinations length must be a finite non-negative integer\"]\n"),
        (b"[pick(.),pick(empty),pick(empty,.a),pick(.a,.),[.,pick(.,.a.b)]]", b"{\"a\":{\"c\":1}}", b"[{\"a\":{\"c\":1}},null,{\"a\":{\"c\":1}},{\"a\":{\"c\":1}},[{\"a\":{\"c\":1}},{\"a\":{\"c\":1,\"b\":null}}]]\n"),
        (b"[try walk(if type==\"number\" then error(\"n\") else . end) catch .,walk(if type==\"number\" then .+1 else . end)]", b"{\"a\":[1]}", b"[\"n\",{\"a\":[1]}]\n"),
        (b"[(0|while(.;empty)),(1|while(.;empty)),(0|until(.;.+1)),(\"a\"|while(.;.+1)),([]|while(.;.+1))]", b"null", b"[0,1,0,\"a\",[]]\n"),
        (b"[(-1.2|floor),(4|sqrt),(1|log),(2|log),(10|log),(pow(2;3)),(pow(2;-0.5)),(pow(10;-2))]", b"null", b"[-2,2,0,0.6931471805599453,2.302585092994046,8,0.7071067811865475,0.01]\n"),
        (b"[(infinite|isinfinite),(-infinite|isinfinite),(nan|isinfinite),(nan|isnan),(5e-324|isnormal),(0|isnormal)]", b"null", b"[true,true,true,true,true,false]\n"),
        (b"[(5e-324|frexp),(1.7976931348623157e308|frexp),(5e-324|significand),(1.7976931348623157e308|significand)]", b"null", b"[[0.5,-1073],[0,1025],1,0]\n"),
        (b"[(1|ldexp(1023)),(1|ldexp(1024)|isinfinite),(1|ldexp(-1074)),(1|ldexp(-1075)),(1|ldexp(1.9)),(1|ldexp(-1.9))]", b"null", b"[8.98846567431158e+307,true,5e-324,0,3.7321319661472296,0.2679433656340733]\n"),
        (b"[(0.5|ldexp(0.5;2)),(pow(2,3;2,3)),(pow(nan;0)),(pow(1;infinite)|isnan),(infinite|frexp|map(isinfinite)),(nan|frexp|map(isnan))]", b"null", b"[0.7071067811865476,4,1,true,[true,true],[true,true]]\n"),
        (b"[null,\"x\",[],{},true]|map(ldexp(error(\"zz\")))", b"null", b"[null,null,null,null,null]\n"),
        (b"[(1|ldexp(2)),(1|ldexp),(try (1|ldexp(error(\"zz\"))) catch .),(1|ldexp(empty)|isnan)]", b"null", b"[4,null,\"zz\",true]\n"),
        (b"[now,(0|todate),(\"1970-01-01T00:00:00Z\"|fromdate),(1700000000|gmtime),([2023,10,14,22,13,20]|mktime)]", b"null", b"[0,\"1970-01-01T00:00:00Z\",0,[2023,10,14,22,13,20,2,317],1700000000]\n"),
        (b"[(1700000000|strftime(\"%Y-%m-%d %H:%M:%S %A %B %Z %%\")),(\"2023-11-14T22:13:20Z\"|strptime(\"%Y-%m-%dT%H:%M:%SZ\"))]", b"null", b"[\"2023-11-14 22:13:20 Tuesday November UTC %\",[2023,10,14,22,13,20,2,317]]\n"),
        (b"[[{\"a\":[1,{}]}|tostream],({\"a\":[1,{}]}|fromstream(tostream)),[1|truncate_stream([[0],1],[[0,1],2],[[0,1]])]]", b"null", b"[[[[\"a\",0],1],[[\"a\",1],{}],[[]]],{\"a\":[1,{}]},[[[1],2],[[1]]]]\n"),
        (b"[(builtins|length),(42|debug),input_line_number]", b"null", b"[135,42,1]\n"),
        (b"[fromstream([[\"__proto__\"],1]),fromstream([[\"constructor\",\"x\"],1]),fromstream([[\"a\",\"constructor\"],1]),fromstream([[\"__proto__\",0],1]),fromstream([[0],1],[[\"x\",0],2]),fromstream([[0],1],[[\"a\"],2]),fromstream([[\"a\"],1],[[0],2])]", b"null", b"[{},{\"x\":1},{\"a\":{}},{\"0\":1},[2],[1],{\"0\":2,\"a\":1}]\n"),
        (b"fromstream(tostream)", b"{\"constructor\":1,\"prototype\":{\"a\":2},\"k\":3}", b"{\"a\":2,\"k\":3}\n"),
        (b"[(try fromstream([[null],1])catch.),(try fromstream([[\"a\"],1],[[true],2])catch.),(try fromstream([[],5],[[null],1])catch.),(try fromstream([[\"a\"],1],[[{}],2])catch.)]", b"null", b"[\"stream path components must be strings or integers\",\"stream path components must be strings or integers\",\"stream path components must be strings or integers\",\"stream path components must be strings or integers\"]\n"),
        (b"[[1|fromstream],[1|truncate_stream],[1|strftime],[\"x\"|strptime]]", b"null", b"[[1],[],[null],[null]]\n"),
        (b"[(try([null,0,1]|mktime)catch.),(try([1970,null,1]|mktime)catch.),([1970,0,null,0,0,0]|mktime),([1970,0,true]|mktime),([1970,0,\"5\",0,0,0]|mktime),([1970,0,1,0,0,\"x\"]|mktime),(try([1970,0,1,{},0,0]|mktime)catch.),([1970,0,1,null,0,0]|strftime(\"%Y-%m-%d %H:%M:%S\"))]", b"null", b"[\"mktime requires parsed datetime inputs\",\"mktime requires parsed datetime inputs\",0,0,345600,null,\"Cannot convert object to primitive value\",\"1970-01-01 00:00:00\"]\n"),
        (b"[(1425599621|strftime(\"%%Y\")),(1425599621|strftime(\"%%%%Y\")),(1425599621|strftime(\"%%A\")),(1425599621|strftime(\"%%m %%d\"))]", b"null", b"[\"%2015\",\"%%2015\",\"%Thursday\",\"%03 %05\"]\n"),
        (b"[(try(8640000000000.5|todate)catch.),([1970,0,1,1e18,-1e18]|mktime),([1970,1e9,1,-7.3e11]|mktime),([2000000,-23976360,1]|mktime),(try(\"x\"|strftime(1))catch.),(try(1e300|strftime(1))catch.),((-infinite)|[truncate_stream([[0],4],[[],5],[[]])])]", b"null", b"[\"todate timestamp is outside the supported range\",null,null,null,\"strftime/1 requires a string format\",\"strftime/1 requires a string format\",[[[0],4],[[],5],[[]]]]\n"),
        (b"[(0|significand|type),(0|significand|isnan),(0|significand+1),(0|significand|floor),((-0)|significand|type),((-0)|significand|isnan),((-0)|significand+1)]", b"null", b"[\"number\",true,null,null,\"number\",true,null]\n"),
        (b"[(infinite|significand|isnan),((-infinite)|significand|isnan),(infinite|significand|type),((-infinite)|significand+1)]", b"null", b"[true,true,\"number\",null]\n"),
        (b"[(1.0000000000000002|log),(3|log),(7|log)]", b"null", b"[2.2204460492503128e-16,1.0986122886681098,1.9459101490553132]\n"),
        (b"[pow(2;1.5),pow(2;3.7),pow(3;0.3333333333333333),pow(100;0.01)]", b"null", b"[2.8284271247461903,12.99603834169977,1.4422495703074083,1.0471285480508996]\n"),
        (b"[(1|ldexp(1.5)),(3|ldexp(2.5)),(1|ldexp(10.5)),(1|ldexp(\"2.5\"))]", b"null", b"[2.8284271247461903,16.970562748477143,1448.1546878700494,5.656854249492381]\n"),
        (b"[pow(2;-1074),pow(2;-1073),pow(2;-1075),pow(2;-1050),pow(2;-1060),pow(2;-1070),pow(4;-537),pow(8;-358),pow(10;-323),pow(10;-324),pow(32;-214),pow(64;-179),pow(-2;-1074),pow(-2;-1073),(pow(2;-1074)==5e-324),(pow(2;-1074)|tojson)]", b"null", b"[5e-324,1e-323,0,8.289046e-317,8.095e-320,8e-323,5e-324,5e-324,1e-323,0,8e-323,5e-324,5e-324,-1e-323,true,\"5e-324\"]\n"),
        (b"[(0.5|ldexp(1024)|isinfinite),(0.75|ldexp(1024)|isinfinite),(0.9|ldexp(1024)|isinfinite),(0.99|ldexp(1024)|isinfinite),(0.9999999999999999|ldexp(1024)|isinfinite),(0.25|ldexp(1025)|isinfinite),(0.125|ldexp(1026)|isinfinite),(0|ldexp(1024)|isnan),((-0)|ldexp(1024)|isnan),(0.5|ldexp(1023.9999))]", b"null", b"[true,true,true,true,true,true,true,true,true,8.987842662939943e+307]\n"),
        (b"[(2|ldexp(-1075)),(3|ldexp(-1075)),(3|ldexp(-1076)),(3|ldexp(-1074.5)),(3|ldexp(-1075)==0),(4|ldexp(-1076)),(2|ldexp(-1074)),(1|ldexp(-1074.5)),(1|ldexp(-1074.9999)),(infinite|ldexp(-1075)|isnan),(infinite|ldexp(-1074.9999)|isinfinite)]", b"null", b"[0,0,0,1.5e-323,true,0,1e-323,5e-324,5e-324,true,true]\n"),
        (b"[pow(1.0001;-10000),pow(1.0001;10000),pow(1.001;-10000),pow(0.9999;10000),pow(1.01;-10000),pow(1.000001;1000000),pow(1.0000001;100000000),pow(1.0000001;1000000000),pow(0.9999999;1000000000)]", b"null", b"[0.3678978343771642,2.7181459268249255,0.000045627345880055996,0.36786104643297046,6.113109478761544e-44,2.7182804690957534,22026.454910182532,2.6881038582144647e+43,3.720057571493637e-44]\n"),
        (b"[(pow(1.0001;-10000)==0.3678978343771642),(pow(10;308)==1e308),pow(1.1;100),pow(1.1;4),(pow(1.0000001;100000000)>22026.4549),pow(1.0000001;100000000.5),pow(1.0000000001;1e10),pow(1.0000000001;10000000000.5),pow(1.0000000000000002;1e16)]", b"null", b"[true,true,13780.61233982238,1.4641000000000004,true,22026.45601150525,2.7182820532347876,2.7182820533707015,9.21143870499353]\n"),
        (b"[pow(1.7976931348623157e308;1),pow(1.7976931348623157e308;-1),pow(5e-324;1),(pow(5e-324;-1)|isinfinite),(pow(1.0001;1e21)|isinfinite),pow(0.9999;1e21),pow(2;1e-21),(pow(-0;3)),(pow(-0;-3)|isinfinite),(pow(-infinite;3)|isinfinite),(pow(-infinite;-3))]", b"null", b"[1.7976931348623157e+308,5.562684646268003e-309,5e-324,true,true,0,1,0,true,true,0]\n"),
        (b"[(1.2|ceil),(-1.2|ceil),(-0.4|ceil),(2.5|round),(-2.5|round),(-0.4|round),(-1.7|trunc),(-2.5|abs),(-2.5|fabs),(0.5|nearbyint),(2.5|nearbyint),(-2.5|nearbyint),(1.75|modf),(-1.75|modf),(null|ceil),(\"1.5\"|round),(infinite|ceil|isinfinite),(nan|round|isnan),(-infinite|trunc|isinfinite),(0.49999999999999994|round),(4503599627370495.5|round),(\"1.5\"|abs),(\"x\"|fabs)]", b"null", b"[2,-1,0,3,-2,0,-1,2.5,2.5,1,3,-2,[0.75,1],[-0.75,-1],null,null,true,true,true,0,4503599627370496,\"1.5\",\"x\"]\n"),
        (b"[(1|exp),(0|exp2),(3|exp2),(8|log2),(100|log10),(8|logb),(0.5|logb),(27|cbrt),(-27|cbrt),(1|expm1),(1|log1p),((0|log2|isinfinite) and (0|log2|isnan|not)),(-1|log2|isnan),((0|log10|isinfinite) and (0|log10|isnan|not)),(5e-324|logb),(1e-10|log1p),(1e-16|log1p),(-0.5|log1p),(2|log10)]", b"null", b"[2.718281828459045,1,8,3,2,3,-1,3,-3,1.7182818284590453,0.6931471805599453,true,true,true,-1074,9.999999999500001e-11,1e-16,-0.6931471805599453,0.3010299956639812]\n"),
        (b"[(infinite|exp|isinfinite),(-infinite|exp),(nan|exp|isnan),((1024|exp2|isinfinite) and (1024|exp2|isnan|not)),(-1074|exp2),(-1075|exp2),(infinite|log2|isinfinite),(nan|logb|isnan),(0|logb|isinfinite),((-1|log1p|isinfinite) and (-1|log1p|isnan|not)),(-2|log1p|isnan),((1000|expm1|isinfinite) and (1000|expm1|isnan|not) and (1000|expm1|.>0)),(-1000|expm1),(8|cbrt),(2|cbrt),(0.5|exp2),(-0.5|exp2),(1.5|exp2),(2|log1p)]", b"null", b"[true,0,true,true,5e-324,0,true,true,true,true,true,true,-1,2,1.2599210498948732,1.4142135623730951,0.7071067811865475,2.8284271247461903,1.0986122886681098]\n"),
        (b"[(0.5|asin),(0.5|acos),(1|atan),(atan2(1;2)),(atan2(2;1)),(0|asin),(-1|asin),(1|acos),(2|asin|isnan),(10|atan),(-0.5|acos),(2|acos|isnan),(5e-324|asin),(atan2(0;-1)),(atan2(-0;-1)),(atan2(infinite;infinite)),(atan2(1;nan)|isnan),(null|atan),(atan2(\"1\";2)),(atan2((-0.4|round);-1)),(4503599627370495.5|atan),(-0.5|asin),(-0.25|asin),(-0.5|acos)]", b"null", b"[0.5235987755982989,1.0471975511965979,0.7853981633974483,0.4636476090008061,1.1071487177940904,0,-1.5707963267948966,0,true,1.4711276743037347,2.0943951023931957,true,5e-324,3.141592653589793,-3.141592653589793,0.7853981633974483,true,null,null,-3.141592653589793,1.5707963267948963,-0.5235987755982989,-0.25268025514207865,2.0943951023931957]\n"),
        (b"[(0|sin),(1|sin),(10|sin),(100|sin),(1e10|sin),(1|cos),(10|cos),(100|cos),(1.5707963267948966|cos),(1|tan),(10|tan),(2|tan),(3.141592653589793|sin),(infinite|sin|isnan),(nan|tan|isnan),(1|sin(empty)),(-1|cos)]", b"null", b"[0,0.8414709848078965,-0.5440211108893698,-0.5063656411097588,-0.4875060250875107,0.5403023058681398,-0.8390715290764524,0.8623188722876839,6.123233995736766e-17,1.5574077246549023,0.6483608274590866,-2.185039863261519,1.2246467991473532e-16,true,true,0.8414709848078965,0.5403023058681398]\n"),
        (b"[(1|sinh),(1|cosh),(1|tanh),(0|sinh),(710|sinh|isinfinite),(710|cosh|isinfinite),(20|sinh),(20|cosh),(10|tanh),(0.5|cosh),(-1|sinh),(100|sinh),(nan|tanh|isnan),(infinite|cosh|isinfinite),(-infinite|tanh),(1e-10|sinh),(1e-10|tanh),(2|sinh),(10|cosh)]", b"null", b"[1.1752011936438014,1.5430806348152437,0.7615941559557649,0,false,false,242582597.70489514,242582597.70489514,0.9999999958776927,1.1276259652063807,-1.1752011936438014,1.3440585709080678e+43,true,true,-1,1e-10,1e-10,3.6268604078470186,11013.232920103323]\n"),
        (b"[(3|hypot(4)),(1e308|hypot(1e308)),(2|copysign(-1)),(-2|copysign(1)),(infinite|copysign(0)|isnan),(atan2((2|copysign(-0));-1)),(2|fmax(3)),(nan|fmax(1)|isnan),(2|fmin(3)),(atan2((0|fmin(-0));-1)),(5|fdim(2)),(2|fdim(5)),(infinite|fdim(infinite)|isnan),(5.5|remainder(2)),(3|remainder(2)),(3|drem(2)),(5.5|remainder(infinite)|isnan),(1.5|scalbln(2)),(1|scalbln(1.9)),(0|scalbln(1024)|isnan),(null|hypot(4)),(3|hypot(\"4\")),(3|hypot([])),(try (3|hypot({})) catch .),(3|hypot(empty)),(null|hypot(error(\"zz\")))]", b"null", b"[5,1.4142135623730951e+308,-2,2,true,-3.141592653589793,3,true,2,-3.141592653589793,3,0,true,-0.5,-1,-1,true,6,3.7321319661472296,true,null,5,3,\"Cannot convert object to primitive value\",null,null]\n"),
        (b"[(10|fma(2;3)),(10|fma(\"2\";3)),(10|fma(2;\"x\")),(10|fma(2;[4,5])),(10|fma(2;null)),(10|fma(2;true)),(infinite|fma(2;\"x\")),(nan|fma(2;\"x\")),(10|fma(2;3;error(\"zz\"))),(10|fma(empty;3)),(try (10|fma(empty;error(\"zz\"))) catch .),(try (10|fma(2;{})) catch .),(null|fma(error(\"zz\"))),(10|fma(2,20;3,30)),(-5.840668424843625e-7|fma(-25624300.512277573;1.1910551456327287e-9))]", b"null", b"[23,23,\"20x\",\"204,5\",20,21,\"Infinityx\",\"NaNx\",23,null,\"zz\",\"Cannot convert object to primitive value\",null,23,14.966304292267449]\n"),
        (b"[(710|expm1|isinfinite),(710|expm1|isnan|not),(710|expm1|.>0),(1000|expm1|isinfinite),(1000|expm1|isnan|not),(1000|expm1|.>0),(5e-324|log1p),(1.5e-323|log1p),(-5e-324|log1p),(2.5e-323|log1p),(1.7976931348623157e308|cbrt),(1.797693134862315e308|cbrt),(-1.7976931348623157e308|cbrt)]", b"null", b"[true,true,true,true,true,true,5e-324,1.5e-323,-5e-324,2.5e-323,5.643803094122362e+102,5.643803094122361e+102,-5.643803094122362e+102]\n"),
        (b"[(1.3e300|atan),(1.34e300|atan),(1.35e300|atan),(-1.35e300|atan),(atan2(1e301;1)),(atan2(1;1e301)),(atan2(1;-1e301)),(atan2(1e308;1e308)),(atan2(-1e301;1)),(atan2(1;-1e308))]", b"null", b"[1.5707963267948966,1.5707963267948966,1.5707963267948966,-1.5707963267948966,1.5707963267948966,9.999999999999999e-302,3.141592653589793,0.7853981633974483,-1.5707963267948966,3.141592653589793]\n"),
        (b"[(1.5e19|sin),(1.5e19|cos),(1.5e19|tan),(1e20|sin),(1e20|cos),(1e20|tan),(1e50|sin),(1e50|cos),(1e308|sin),(1e308|cos),(1e308|tan),(1.7976931348623157e308|sin),(1.7976931348623157e308|cos),(-1e308|sin),(-1.5e19|cos),((1e308|sin|fabs) <= 1),((1e308|cos|fabs) <= 1)]", b"null", b"[-0.20743915424641413,-0.9782479221984233,0.21205171975242706,-0.6452512852657808,0.7639704044417283,-0.8446024630198843,-0.4805001434937588,0.8769946477045781,0.4533964905016491,-0.8913089376870335,-0.5086861259107568,0.004961954789184062,-0.9999876894265599,-0.4533964905016491,-0.9782479221984233,true,true]\n"),
        (b"[(null|atan2(error(\"q\"))),(3|fma(error(\"q\"))),(3|hypot(empty)|type),(3|hypot(empty)+1),(3|fmax(empty)//5),(infinite|hypot(empty)|.>0),(3|copysign(empty)|isnan),(3|fmin(empty)|isnan),(3|fdim(empty)|isnan),(3|remainder(empty)|isnan),(3|drem(empty)|isnan),(3|scalbln(empty)|isnan),(3|fma(2;empty)|isnan),(3|fma(empty;2)|isnan),[3|fma(empty;\"abc\")],(try (3|fma(empty;{})) catch .),(try (3|fma({};empty)) catch .),(atan2(empty;1)),(3|hypot),(3|fma(2))]", b"null", b"[null,null,\"number\",null,null,true,true,true,true,true,true,true,true,true,[\"NaNabc\"],\"Cannot convert object to primitive value\",\"Cannot convert object to primitive value\",null,null,null]\n"),
        (b"[(5e-324|acos),(1e-310|acos),(7.4e-301|acos),(-5e-324|acos),(-1e-310|acos),(-7.4e-301|acos),(0.25|acos)]", b"null", b"[1.5707963267948966,1.5707963267948966,1.5707963267948966,1.5707963267948966,1.5707963267948966,1.5707963267948966,1.318116071652818]\n"),
        (b"[(4.9122043947e-314|cbrt),(-1.30040084e-316|cbrt),(atan2(1.6877253e-316;3.17477245082609e-300)),(atan2(2.6467847e-316;3.5189090727e-314))]", b"null", b"[3.662341260006821e-105,-5.06631762421331e-106,5.3160511751343604e-17,0.007521464029883538]\n"),
        (b"[(5.319372648326541e255|cos),(5.319372648326541e255|tan),(1.0638745296653083e256|sin),(5257647414609480000|cos),(5257647414609480000|tan),(3632550336201755600|sin)]", b"null", b"[-4.687165924254628e-19,-2133485385753704000,-9.374331848509255e-19,7.270536839292784e-16,1375414253588008,-1.6392139462459446e-15]\n"),
    ];
    for &(filter, json, want) in cases {
        let fast = render_all(filter, json, 0, &[]).map_err(|_| format!("fast failed: {}", String::from_utf8_lossy(filter)))?;
        let slow = render_all(filter, json, 1, &[]).map_err(|_| format!("slow failed: {}", String::from_utf8_lossy(filter)))?;
        if fast != want || slow != want {
            return Err(format!("mismatch for {}: fast={:?} slow={:?} want={:?}",
                String::from_utf8_lossy(filter), fast, slow, want));
        }
    }
    let lim = render_all(b"[range(100)]", b"null", 0, &[("maxJqIterations", 10)]);
    if !matches!(lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxJqIterations", .. }))) {
        return Err("expected maxJqIterations limit on range(100)".into());
    }
    let sort_lim = render_all(b"sort", b"[1,2,3,4,5,6,7,8]", 0, &[("maxWorkUnits", 5)]);
    if !matches!(sort_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxWorkUnits", .. }))) {
        return Err("expected maxWorkUnits limit on sort".into());
    }
    let re_lim = render_all(b"gsub(\"a\"; \"bbbb\")", b"\"aaaaaaaaaaaa\"", 0, &[("maxStringLength", 16)]);
    if !matches!(re_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxStringLength", .. }))) {
        return Err("expected maxStringLength limit on gsub".into());
    }
    let b64_lim = render_all(b"@base64", b"\"aaaaaaaaaaaaaaaa\"", 0, &[("maxStringLength", 10)]);
    if !matches!(b64_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxStringLength", .. }))) {
        return Err("expected maxStringLength limit on @base64".into());
    }
    let until_lim = render_all(b"until(false; . + 1)", b"0", 0, &[("maxJqIterations", 10)]);
    if !matches!(until_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxJqIterations", .. }))) {
        return Err("expected maxJqIterations limit on until".into());
    }
    let rep_lim = render_all(b"repeat(1)", b"0", 0, &[("maxJqIterations", 10)]);
    if !matches!(rep_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxJqIterations", .. }))) {
        return Err("expected maxJqIterations limit on repeat".into());
    }
    let depth_lim = render_all(b"[range(200)|0] as $p|fromstream([$p,1])", b"null", 0, &[("maxQueryDepth", 100)]);
    if !matches!(depth_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. }))) {
        return Err("expected maxQueryDepth limit on fromstream path".into());
    }
    let depth_lim2 = render_all(b"[range(200)|0] as $p|fromstream([[],1],[$p,1])", b"null", 0, &[("maxQueryDepth", 100)]);
    if !matches!(depth_lim2, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. }))) {
        return Err("expected maxQueryDepth limit on later fromstream path".into());
    }
    let work_lim = render_all(b"[range(200)|0] as $p|fromstream((range(20)|[$p,1]))", b"null", 0, &[("maxWorkUnits", 1000)]);
    if !matches!(work_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxWorkUnits", .. }))) {
        return Err("expected maxWorkUnits limit on fromstream paths".into());
    }
    let neg_lim = render_all(b"try fromstream([[-1],1]) catch .", b"null", 0, &[]);
    if !matches!(neg_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxArrayElements", .. }))) {
        return Err("expected maxArrayElements limit on negative stream index".into());
    }
    let frac_lim = render_all(b"try fromstream([[\"a\"],1],[[1.5],2]) catch .", b"null", 0, &[]);
    if !matches!(frac_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxArrayElements", .. }))) {
        return Err("expected maxArrayElements limit on fractional stream index".into());
    }
    let nan_lim = render_all(b"try fromstream([[nan],1]) catch .", b"null", 0, &[]);
    if !matches!(nan_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxArrayElements", .. }))) {
        return Err("expected maxArrayElements limit on nan stream index".into());
    }
    let huge_lim = render_all(b"try fromstream([[1e21],1]) catch .", b"null", 0, &[]);
    if !matches!(huge_lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxArrayElements", .. }))) {
        return Err("expected maxArrayElements limit on huge stream index".into());
    }
    Ok(())
}
