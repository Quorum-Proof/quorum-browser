"""Only data values may vary in an offline batch. Record count and failure must be exact."""
import json
from pathlib import Path
import sys
import unittest
sys.path.insert(0,str(Path(__file__).parent))
from matrix import compile_jobs

class MatrixTests(unittest.TestCase):
    def compile(self,extra,b=b'sku\nred\n'):
        return compile_jobs(json.dumps({'steps':[{'op':'open','url':'/'},{'op':'fill','target':'#input','value':'{{sku}}'},extra]}),b)
    def test_expands_values_without_reinterpreting_data(self):
        count,job=self.compile({'op':'expect','target':'p','text':'{{sku}}'},b'sku\n{{next}}\n"red,blue"\n')
        self.assertEqual(count,2)
        self.assertEqual(json.loads(job(0))['steps'][-1]['text'],'{{next}}')
        self.assertEqual(json.loads(job(1))['steps'][1]['value'],'red,blue')
    def test_no_placeholder_in_selector_even_if_also_used_in_value(self):
        with self.assertRaisesRegex(ValueError,'Step 3.*target'):
            self.compile({'op':'expect','target':"[data-sku='{{sku}}']",'count':0})
    def test_invalid_column(self):
        for header in [b'sku,sku\n1,2\n', b'other\nA\n', b'sku\n',b'sku\nred,blue\n',b'sku\n'+b'A\n'*65]:
            with self.assertRaises(ValueError):self.compile({'op':'expect','target':'p','count':1},header)
    def test_no_unchecked_batch(self):
        with self.assertRaises(ValueError):self.compile({'op':'settle'})
    def test_invalid_template(self):
        with self.assertRaises(ValueError):self.compile({'op':'expect','target':'p','text':'{{bad key}}'})
if __name__=='__main__':unittest.main()
