# tidyframe

Helpers for cleaning pandas DataFrames.

## Install

    pip install tidyframe

For development:

    git clone https://github.com/example/tidyframe
    cd tidyframe
    pip install -r requirements-dev.txt
    pytest

## Usage

```python
from tidyframe import clean
df = clean(df, drop_empty=True)
```
